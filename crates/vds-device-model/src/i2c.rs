//! Generic declarative I2C device runtime.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use vds_core::{
    clock::SimulatorClock,
    device::{
        BusType, Device, DeviceError, DeviceTransfer, FaultErrorCode, FaultFailure, I2cMessage,
        I2cTransfer, RegisterOperation, RegisterSnapshot, RegisterTrace,
    },
    event::{DeviceEvent, DueEvents, EventScheduler},
    fault::{FaultAction, FaultActivation, FaultContext, FaultDefinition, FaultEngine},
};
use vds_registers::{RegisterEngine, RegisterError};

use crate::{
    I2cBusDefinition, ModelError, apply_stuck,
    behavior::{BehaviorEvent, BehaviorRuntime},
    map_access, map_due_error, map_register_error,
    signals::SignalOutputs,
};

/// Fault `target.command` of one register byte read.
pub(crate) const I2C_READ_COMMAND: &str = "i2c_read";
/// Fault `target.command` of one register byte write.
pub(crate) const I2C_WRITE_COMMAND: &str = "i2c_write";

#[derive(Clone, Copy)]
struct StuckRegister {
    value: u64,
    mask: Option<u64>,
    persistent: bool,
}

struct I2cState {
    pointer: u64,
    registers: RegisterEngine,
    scheduler: EventScheduler<BehaviorEvent>,
    behavior: BehaviorRuntime,
    unmodeled_bytes: BTreeMap<u64, u8>,
    fault_engine: FaultEngine,
    stuck: BTreeMap<u64, StuckRegister>,
    /// Events that ran but were not returned yet, also after an error.
    unreported: Vec<DeviceEvent>,
}

impl I2cState {
    /// Re-applies a stuck-at fault after the register's value changed.
    fn hold_stuck(&mut self, address: u64) -> Result<(), DeviceError> {
        let Some(stuck) = self.stuck.get(&address).copied() else {
            return Ok(());
        };
        let current = self
            .registers
            .read_internal(address)
            .map_err(|error| map_register_error(&error, RegisterOperation::Read, None))?
            .value;
        self.force(address, apply_stuck(current, stuck.value, stuck.mask))
    }

    /// Re-applies every stuck-at fault after the behavior wrote registers.
    fn hold_all_stuck(&mut self) -> Result<(), DeviceError> {
        let held = self.stuck.keys().copied().collect::<Vec<_>>();
        held.into_iter()
            .try_for_each(|address| self.hold_stuck(address))
    }

    /// Runs the scheduled behavior due by `until_ns`, each event at its
    /// deadline, and adds the result to `unreported`.
    fn apply_due_events(&mut self, until_ns: u64) -> Result<(), DeviceError> {
        let mut due = DueEvents::new(until_ns);
        while let Some(event) = due
            .pop(&mut self.scheduler, |_| true)
            .map_err(|error| map_due_error(error, until_ns))?
        {
            let before = self.unreported.len();
            self.behavior.run_scheduled(
                event.id,
                event.payload,
                &mut self.registers,
                &mut self.scheduler,
                event.deadline_ns,
                &mut self.unreported,
            )?;
            if self.unreported.len() > before {
                self.hold_all_stuck()?;
            }
        }
        Ok(())
    }

    fn force(&mut self, address: u64, value: u64) -> Result<(), DeviceError> {
        self.registers
            .write_internal(address, value)
            .map(|_| ())
            .map_err(|error| map_register_error(&error, RegisterOperation::Write, Some(value)))
    }
}

/// Declarative byte-register I2C device with Linux combined-transfer semantics.
pub struct GenericI2cDevice {
    id: String,
    definition: I2cBusDefinition,
    signals: Option<SignalOutputs>,
    clock: Arc<dyn SimulatorClock>,
    state: Mutex<I2cState>,
}

impl GenericI2cDevice {
    pub(crate) fn new(
        id: String,
        definition: I2cBusDefinition,
        mut registers: RegisterEngine,
        mut behavior: BehaviorRuntime,
        signals: Option<SignalOutputs>,
        faults: Vec<FaultDefinition>,
        clock: Arc<dyn SimulatorClock>,
    ) -> Result<Self, ModelError> {
        let mut scheduler = EventScheduler::new();
        behavior.initialize(&mut registers, &mut scheduler, clock.now_ns())?;
        Ok(Self {
            id,
            definition,
            signals,
            clock,
            state: Mutex::new(I2cState {
                pointer: 0,
                registers,
                scheduler,
                behavior,
                unmodeled_bytes: BTreeMap::new(),
                fault_engine: FaultEngine::new(faults),
                stuck: BTreeMap::new(),
                unreported: Vec::new(),
            }),
        })
    }

    fn pointer_from(bytes: &[u8]) -> u64 {
        bytes
            .iter()
            .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte))
    }

    fn advance(&self, pointer: &mut u64) {
        if self.definition.auto_increment {
            let address_bits = u32::from(self.definition.register_address_bytes) * 8;
            let address_mask = u64::MAX >> (64 - address_bits);
            *pointer = pointer.wrapping_add(1) & address_mask;
        }
    }

    /// Applies the faults matching one register byte access and returns the
    /// XOR mask for the byte on the wire.
    fn apply_faults(
        &self,
        state: &mut I2cState,
        command: &'static str,
        events: &mut Vec<DeviceEvent>,
    ) -> Result<u8, DeviceError> {
        let address = state.pointer;
        let register = state.registers.metadata(address).ok();
        let activations = state.fault_engine.evaluate(FaultContext {
            device: &self.id,
            command,
            register: register.as_ref().map(|register| register.name.as_str()),
            state: None,
        });
        let now_ns = self.clock.now_ns();
        let mut corruption = 0;
        for activation in &activations {
            let failure = |code, duration_ns, message: &str| {
                Err(fault_failure(
                    activation,
                    command,
                    code,
                    duration_ns,
                    now_ns,
                    message,
                ))
            };
            match &activation.action {
                FaultAction::Timeout { duration_ms } => {
                    return failure(
                        FaultErrorCode::Timeout,
                        Some(duration_ms.saturating_mul(1_000_000)),
                        "operation timed out by fault",
                    );
                }
                FaultAction::ReturnError { message, .. } => {
                    return failure(FaultErrorCode::ReturnError, None, message);
                }
                FaultAction::Drop => {
                    return failure(FaultErrorCode::Dropped, None, "operation dropped by fault");
                }
                // Model validation rejects delays on I2C devices.
                FaultAction::Delay { .. } => {
                    return failure(
                        FaultErrorCode::ActionFailed,
                        None,
                        "delay faults are not supported on I2C devices",
                    );
                }
                FaultAction::CorruptResponse { xor_mask } => corruption ^= xor_mask,
                FaultAction::ForceRegisterValue { value } => state.force(address, *value)?,
                FaultAction::StuckAt { value, mask } => {
                    state.stuck.insert(
                        address,
                        StuckRegister {
                            value: *value,
                            mask: *mask,
                            persistent: activation.persistent,
                        },
                    );
                    state.hold_stuck(address)?;
                }
            }
            events.push(DeviceEvent::FaultTriggered {
                fault_id: activation.id.clone(),
                command: command.to_owned(),
                trigger: activation.trigger.name(),
                trigger_count: activation.trigger_count,
                action: activation.action.name(),
                virtual_time_ns: now_ns,
                result: "applied",
            });
        }
        Ok(corruption)
    }

    fn read_byte(
        &self,
        state: &mut I2cState,
        transfer: &mut I2cTransfer,
    ) -> Result<u8, DeviceError> {
        let corruption = self.apply_faults(state, I2C_READ_COMMAND, &mut transfer.events)?;
        let pointer = state.pointer;
        let value = match state.registers.read_clearing(pointer) {
            Ok(read) => {
                transfer.registers.push(pointer);
                state.hold_stuck(pointer)?;
                u8::try_from(read.value).map_err(|_| {
                    DeviceError::InvalidRequest(format!(
                        "I2C register 0x{pointer:X} does not fit one byte"
                    ))
                })?
            }
            Err(RegisterError::UnknownAddress { .. }) => {
                state.unmodeled_bytes.get(&pointer).copied().unwrap_or(0)
            }
            Err(error) => return Err(map_register_error(&error, RegisterOperation::Read, None)),
        };
        self.advance(&mut state.pointer);
        Ok(value ^ corruption)
    }

    fn write_byte(
        &self,
        state: &mut I2cState,
        byte: u8,
        now_ns: u64,
        transfer: &mut I2cTransfer,
    ) -> Result<(), DeviceError> {
        self.apply_faults(state, I2C_WRITE_COMMAND, &mut transfer.events)?;
        let pointer = state.pointer;
        match state.registers.write(pointer, u64::from(byte)) {
            Ok(_) => {
                transfer.registers.push(pointer);
                state.hold_stuck(pointer)?;
                state.behavior.register_written(
                    pointer,
                    &mut state.registers,
                    &mut state.scheduler,
                    now_ns,
                    &mut transfer.events,
                )?;
                state.hold_all_stuck()?;
            }
            Err(RegisterError::UnknownAddress { .. }) => {
                state.unmodeled_bytes.insert(pointer, byte);
            }
            Err(error) => {
                return Err(map_register_error(
                    &error,
                    RegisterOperation::Write,
                    Some(u64::from(byte)),
                ));
            }
        }
        self.advance(&mut state.pointer);
        Ok(())
    }

    fn run_messages(
        &self,
        state: &mut I2cState,
        messages: &[I2cMessage],
        now_ns: u64,
        transfer: &mut I2cTransfer,
    ) -> Result<(), DeviceError> {
        let address_bytes = usize::from(self.definition.register_address_bytes);
        for message in messages {
            if message.read {
                if !message.data.is_empty() {
                    return Err(DeviceError::InvalidRequest(
                        "I2C read message cannot contain write data".to_owned(),
                    ));
                }
                let mut response = Vec::with_capacity(message.read_length);
                for _ in 0..message.read_length {
                    response.push(self.read_byte(state, transfer)?);
                }
                transfer.reads.push(response);
                continue;
            }
            if message.read_length != 0 {
                return Err(DeviceError::InvalidRequest(
                    "I2C write message cannot request read bytes".to_owned(),
                ));
            }
            if message.data.is_empty() {
                continue;
            }
            if message.data.len() < address_bytes {
                return Err(DeviceError::InvalidRequest(format!(
                    "I2C write requires {address_bytes} register-address bytes"
                )));
            }
            state.pointer = Self::pointer_from(&message.data[..address_bytes]);
            for byte in &message.data[address_bytes..] {
                self.write_byte(state, *byte, now_ns, transfer)?;
            }
        }
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, I2cState>, DeviceError> {
        self.state.lock().map_err(|_| {
            DeviceError::InvalidRequest(format!("I2C device '{}' state is unavailable", self.id))
        })
    }
}

fn fault_failure(
    activation: &FaultActivation,
    command: &str,
    code: FaultErrorCode,
    duration_ns: Option<u64>,
    virtual_time_ns: u64,
    message: &str,
) -> DeviceError {
    DeviceError::Fault(Box::new(FaultFailure {
        code,
        fault_id: activation.id.clone(),
        command: command.to_owned(),
        duration_ns,
        trigger: activation.trigger.name(),
        trigger_count: activation.trigger_count,
        action: activation.action.name(),
        virtual_time_ns,
        message: message.to_owned(),
    }))
}

impl Device for GenericI2cDevice {
    fn id(&self) -> &str {
        &self.id
    }

    fn bus_type(&self) -> BusType {
        BusType::I2c
    }

    fn transfer(&self, request: &[u8]) -> Result<DeviceTransfer, DeviceError> {
        self.transfer_i2c(&[I2cMessage {
            read: false,
            data: request.to_vec(),
            read_length: 0,
        }])?;
        Ok(DeviceTransfer::response(Vec::new()))
    }

    fn transfer_spi(
        &self,
        _request: &[u8],
        _rx_length: usize,
        _wire: vds_core::device::SpiWireConfig,
    ) -> Result<DeviceTransfer, DeviceError> {
        Err(DeviceError::InvalidRequest(
            "I2C devices do not support SPI transfers".to_owned(),
        ))
    }

    fn transfer_i2c(&self, messages: &[I2cMessage]) -> Result<I2cTransfer, DeviceError> {
        if messages.is_empty() {
            return Err(DeviceError::InvalidRequest(
                "I2C transfer requires at least one message".to_owned(),
            ));
        }
        let mut state = self.lock()?;
        let now_ns = self.clock.now_ns();
        state.apply_due_events(now_ns)?;
        let mut transfer = I2cTransfer {
            events: std::mem::take(&mut state.unreported),
            ..I2cTransfer::default()
        };
        if let Err(error) = self.run_messages(&mut state, messages, now_ns, &mut transfer) {
            state.unreported = transfer.events;
            return Err(error);
        }
        Ok(transfer)
    }

    fn signal_outputs(&self) -> Result<Vec<vds_core::device::SignalLevel>, DeviceError> {
        let Some(signals) = &self.signals else {
            return Ok(Vec::new());
        };
        let state = self.lock()?;
        signals.evaluate(&state.registers, state.behavior.current_state())
    }

    fn run_due_events(&self) -> Result<Vec<DeviceEvent>, DeviceError> {
        self.run_due_events_until(self.clock.now_ns())
    }

    fn run_due_events_until(&self, until_ns: u64) -> Result<Vec<DeviceEvent>, DeviceError> {
        let mut state = self.lock()?;
        state.apply_due_events(until_ns)?;
        Ok(std::mem::take(&mut state.unreported))
    }

    fn take_unreported_events(&self) -> Vec<DeviceEvent> {
        self.lock()
            .map(|mut state| std::mem::take(&mut state.unreported))
            .unwrap_or_default()
    }

    fn skip_overdue_events(&self, to_ns: u64) -> Result<(), DeviceError> {
        self.lock()?.scheduler.skip_overdue(to_ns);
        Ok(())
    }

    fn next_event_deadline_ns(&self) -> Result<Option<u64>, DeviceError> {
        Ok(self.lock()?.scheduler.next_deadline_ns())
    }

    fn current_state(&self) -> Result<Option<String>, DeviceError> {
        Ok(self.lock()?.behavior.current_state().map(str::to_owned))
    }

    fn reset(&self) -> Result<Vec<DeviceEvent>, DeviceError> {
        let mut state = self.lock()?;
        let state = &mut *state;
        state.pointer = 0;
        state.registers.reset();
        state.unmodeled_bytes.clear();
        state.fault_engine.reset();
        state.stuck.retain(|_, stuck| stuck.persistent);
        state.scheduler.clear();
        let events = state.behavior.reset(
            &mut state.registers,
            &mut state.scheduler,
            self.clock.now_ns(),
        )?;
        state.hold_all_stuck()?;
        Ok(events)
    }

    fn set_fault_enabled(&self, fault_id: &str, enabled: bool) -> Result<bool, DeviceError> {
        Ok(self.lock()?.fault_engine.set_enabled(fault_id, enabled))
    }

    fn faults(&self) -> Result<Vec<vds_core::fault::FaultSnapshot>, DeviceError> {
        Ok(self.lock()?.fault_engine.snapshots())
    }

    fn virtual_time_ns(&self) -> u64 {
        self.clock.now_ns()
    }

    fn read_register(&self, name: &str) -> Result<u64, DeviceError> {
        let state = self.lock()?;
        let metadata = state.registers.metadata_by_name(name).ok_or_else(|| {
            DeviceError::InvalidRequest(format!("device '{}' has no register '{name}'", self.id))
        })?;
        state
            .registers
            .read_internal(metadata.address)
            .map(|read| read.value)
            .map_err(|error| map_register_error(&error, RegisterOperation::Read, None))
    }

    fn write_register(&self, address: u64, value: u64) -> Result<RegisterTrace, DeviceError> {
        let mut state = self.lock()?;
        let write = state
            .registers
            .write(address, value)
            .map_err(|error| map_register_error(&error, RegisterOperation::Write, Some(value)))?;
        state.hold_stuck(address)?;
        Ok(RegisterTrace {
            name: Some(write.register.name),
            address,
            access_type: Some(map_access(write.register.access)),
            operation: RegisterOperation::Write,
            old_value: Some(write.old_value),
            new_value: Some(write.new_value),
        })
    }

    fn registers(&self) -> Result<Vec<RegisterSnapshot>, DeviceError> {
        let state = self.lock()?;
        Ok(state
            .registers
            .snapshots()
            .into_iter()
            .map(|read| RegisterSnapshot {
                write_event: state
                    .behavior
                    .write_event(read.register.address)
                    .map(str::to_owned),
                name: read.register.name,
                address: read.register.address,
                width_bits: read.register.width_bits,
                access: map_access(read.register.access),
                value: read.value,
                reset_value: read.register.reset_value,
                description: read.register.description,
                bitfields: read
                    .register
                    .bitfields
                    .into_iter()
                    .map(|field| vds_core::device::RegisterBitFieldSnapshot {
                        name: field.name,
                        lsb: field.lsb,
                        width: field.width,
                        access: map_access(field.access),
                        description: field.description,
                    })
                    .collect(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vds_registers::{AccessType, RegisterDefinition};

    #[test]
    fn supports_combined_register_write_and_read() {
        let device = GenericI2cDevice::new(
            "sensor".to_owned(),
            I2cBusDefinition {
                register_address_bytes: 1,
                auto_increment: true,
                write_cycle_us: None,
                write_protect: false,
            },
            RegisterEngine::new(vec![
                RegisterDefinition {
                    name: "who_am_i".to_owned(),
                    address: 0x0f,
                    width_bits: 8,
                    reset_value: 0x42,
                    access: AccessType::Ro,
                    description: String::new(),
                    bitfields: Vec::new(),
                    write_event: None,
                },
                RegisterDefinition {
                    name: "control".to_owned(),
                    address: 0x10,
                    width_bits: 8,
                    reset_value: 0,
                    access: AccessType::Rw,
                    description: String::new(),
                    bitfields: Vec::new(),
                    write_event: None,
                },
            ])
            .unwrap(),
            BehaviorRuntime::default(),
            None,
            Vec::new(),
            Arc::new(vds_core::clock::ManualClock::default()),
        )
        .unwrap();
        let transfer = device
            .transfer_i2c(&[
                I2cMessage {
                    read: false,
                    data: vec![0x0f],
                    read_length: 0,
                },
                I2cMessage {
                    read: true,
                    data: Vec::new(),
                    read_length: 2,
                },
            ])
            .unwrap();
        assert_eq!(transfer.reads, [vec![0x42, 0x00]]);

        let transfer = device
            .transfer_i2c(&[
                I2cMessage {
                    read: false,
                    data: vec![0xff, 0x5a],
                    read_length: 0,
                },
                I2cMessage {
                    read: true,
                    data: Vec::new(),
                    read_length: 2,
                },
            ])
            .unwrap();
        assert_eq!(transfer.reads, [vec![0x00, 0x00]]);

        let transfer = device
            .transfer_i2c(&[
                I2cMessage {
                    read: false,
                    data: vec![0xff],
                    read_length: 0,
                },
                I2cMessage {
                    read: true,
                    data: Vec::new(),
                    read_length: 1,
                },
            ])
            .unwrap();
        assert_eq!(transfer.reads, [vec![0x5a]]);
    }
}
