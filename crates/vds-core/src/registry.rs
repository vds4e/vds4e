//! Thread-safe registration and lookup of virtual-device instances.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::{Arc, Mutex, RwLock},
};

use crate::{
    device::{Device, DeviceError, DeviceTransfer, I2cMessage, SpiWireConfig},
    event::{DeviceEvent, MAX_CATCH_UP_INSTANTS},
    topology::SignalRouter,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceSnapshot {
    pub id: String,
    pub bus: String,
    pub state: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceFaultSnapshot {
    pub device_id: String,
    pub fault: crate::fault::FaultSnapshot,
}

/// Registry used by the transaction router to locate virtual devices.
#[derive(Default)]
pub struct DeviceRegistry {
    devices: RwLock<HashMap<String, Arc<dyn Device>>>,
    router: RwLock<Option<Arc<SignalRouter>>>,
    schedule_listener: RwLock<Option<ScheduleListener>>,
    /// Events of a [`Self::run_due_events`] call that returned an error.
    unreported: Mutex<Vec<(String, DeviceEvent)>>,
}

/// Called after a transaction that may have scheduled new device events.
pub type ScheduleListener = Arc<dyn Fn() + Send + Sync>;

impl DeviceRegistry {
    /// Dispatches a raw Ethernet frame to one virtual L2 host.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or rejects the frame.
    pub fn transfer_ethernet(&self, id: &str, frame: &[u8]) -> Result<Vec<Vec<u8>>, DeviceError> {
        self.device(id)?.transfer_ethernet(frame)
    }
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a device and rejects duplicate identifiers.
    ///
    /// # Errors
    ///
    /// Returns an error when another device already uses the same identifier.
    pub fn register(&self, device: Arc<dyn Device>) -> Result<(), DeviceError> {
        let id = device.id().to_owned();
        let mut devices = self
            .devices
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if devices.contains_key(&id) {
            return Err(DeviceError::InvalidRequest(format!(
                "duplicate device id '{id}'"
            )));
        }
        devices.insert(id, device);
        Ok(())
    }

    /// Swaps a registered device for another one with the same identifier.
    ///
    /// # Errors
    /// Returns an error when no such device exists or signal propagation fails.
    pub fn replace(&self, device: Arc<dyn Device>) -> Result<(), DeviceError> {
        let id = device.id().to_owned();
        match self
            .devices
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(&id)
        {
            Some(current) => *current = device,
            None => return Err(DeviceError::NotFound(id)),
        }
        self.after_transaction(Ok(()))
    }

    /// Validates a topology against the registered devices and activates
    /// signal routing. Current signal levels are propagated immediately.
    ///
    /// # Errors
    /// Returns an error when the topology references unknown devices, ports or
    /// lines, has multiple drivers or a cycle, or the initial propagation fails.
    pub fn attach_topology(
        &self,
        topology: &crate::topology::Topology,
        clock: Arc<dyn crate::clock::SimulatorClock>,
    ) -> Result<(), crate::topology::TopologyError> {
        let router = SignalRouter::new(topology, &|id| self.device(id).ok(), clock)?;
        *self
            .router
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(router));
        self.settle()
            .map_err(|error| crate::topology::TopologyError::Validation(error.to_string()))
    }

    /// Installs an observer for signal propagation steps. Returns `false`
    /// when no topology is attached, in which case nothing can be observed.
    pub fn set_signal_observer(&self, observer: crate::topology::SignalObserver) -> bool {
        self.router().is_some_and(|router| {
            router.set_observer(Some(observer));
            true
        })
    }

    /// Registers a callback invoked after each transaction, so a timer driver
    /// can recompute its next deadline without polling.
    pub fn set_schedule_listener(&self, listener: ScheduleListener) {
        *self
            .schedule_listener
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(listener);
    }

    /// Returns whether a topology with at least one connection is active.
    #[must_use]
    pub fn has_topology(&self) -> bool {
        self.router().is_some()
    }

    /// Snapshot of the attached topology's connections; `None` without a topology.
    #[must_use]
    pub fn topology_connections(&self) -> Option<Vec<crate::topology::ConnectionSnapshot>> {
        self.router().map(|router| router.snapshot())
    }

    fn router(&self) -> Option<Arc<SignalRouter>> {
        self.router
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Propagates pending signal changes until stable.
    fn settle(&self) -> Result<(), DeviceError> {
        match self.router() {
            Some(router) => router.settle(&|id| self.device(id)),
            None => Ok(()),
        }
    }

    /// Returns the transaction result unless signal propagation itself failed.
    fn after_transaction<T>(&self, result: Result<T, DeviceError>) -> Result<T, DeviceError> {
        let settled = self.settle();
        let listener = self
            .schedule_listener
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener();
        }
        let value = result?;
        settled?;
        Ok(value)
    }

    /// Routes a configured SPI transaction to a registered device.
    ///
    /// # Errors
    /// Returns an error when the device does not exist or rejects the transfer.
    pub fn transfer_spi(
        &self,
        device_id: &str,
        request: &[u8],
        rx_length: usize,
        wire: SpiWireConfig,
    ) -> Result<DeviceTransfer, DeviceError> {
        crate::device::validate_spi_transfer_size(request.len(), rx_length)?;
        let result = self
            .device(device_id)?
            .transfer_spi(request, rx_length, wire);
        self.after_transaction(result)
    }

    /// Routes an atomic I2C message sequence to a registered device.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or rejects the transfer.
    pub fn transfer_i2c(
        &self,
        device_id: &str,
        messages: &[I2cMessage],
    ) -> Result<crate::device::I2cTransfer, DeviceError> {
        crate::device::validate_i2c_transfer_size(messages)?;
        let result = self.device(device_id)?.transfer_i2c(messages);
        self.after_transaction(result)
    }

    /// Exchanges GPIO line levels with a registered GPIO device.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or rejects the line vector.
    pub fn exchange_gpio(
        &self,
        device_id: &str,
        host_values: &[bool],
    ) -> Result<Vec<bool>, DeviceError> {
        self.device(device_id)?.exchange_gpio(host_values)
    }

    /// Routes bytes received from a UART PTY to a registered device.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or rejects the byte stream.
    pub fn transfer_uart(
        &self,
        device_id: &str,
        request: &[u8],
    ) -> Result<DeviceTransfer, DeviceError> {
        self.device(device_id)?.transfer_uart(request)
    }

    /// Returns declarative GPIO line metadata for adapter provisioning.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or metadata is unavailable.
    pub fn gpio_lines(
        &self,
        device_id: &str,
    ) -> Result<Vec<crate::device::GpioLineSnapshot>, DeviceError> {
        self.device(device_id)?.gpio_lines()
    }

    /// Resets one registered device.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or rejects reset.
    pub fn reset(&self, device_id: &str) -> Result<Vec<DeviceEvent>, DeviceError> {
        let result = self.device(device_id)?.reset();
        self.after_transaction(result)
    }

    /// Reads a register through a registered device's inspection API.
    ///
    /// # Errors
    /// Returns an error when the device or register is unknown.
    pub fn read_register(&self, device_id: &str, name: &str) -> Result<u64, DeviceError> {
        self.device(device_id)?.read_register(name)
    }

    /// Writes a register through a registered device's public control API.
    ///
    /// # Errors
    /// Returns an error when the device or register is unknown, read-only, or
    /// rejects the supplied value.
    pub fn write_register(
        &self,
        device_id: &str,
        address: u64,
        value: u64,
    ) -> Result<crate::device::RegisterTrace, DeviceError> {
        let result = self.device(device_id)?.write_register(address, value);
        self.after_transaction(result)
    }

    /// Returns a registered device's current state.
    ///
    /// # Errors
    /// Returns an error when the device is unknown or unavailable.
    pub fn current_state(&self, device_id: &str) -> Result<Option<String>, DeviceError> {
        self.device(device_id)?.current_state()
    }

    /// Updates matching fault definitions and returns the match count.
    ///
    /// # Errors
    /// Returns an error when a device fault runtime cannot be updated.
    pub fn set_fault_enabled(&self, fault_id: &str, enabled: bool) -> Result<usize, DeviceError> {
        let mut matched = 0;
        for device in self.device_values() {
            matched += usize::from(device.set_fault_enabled(fault_id, enabled)?);
        }
        Ok(matched)
    }

    /// Runs everything that is due and returns the events in order, see
    /// [`Self::run_due_events_with`].
    ///
    /// # Errors
    /// Returns the first error of a device. The events that ran are returned by
    /// the next call, or by [`Self::take_unreported_events`].
    pub fn run_due_events(&self) -> Result<Vec<(String, DeviceEvent)>, DeviceError> {
        let mut events = std::mem::take(
            &mut *self
                .unreported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let result = self.run_due_events_with(&mut |device_id, event| {
            events.push((device_id.to_owned(), event));
        });
        if let Err(error) = result {
            self.unreported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .append(&mut events);
            return Err(error);
        }
        Ok(events)
    }

    /// Takes the events that ran before an error of [`Self::run_due_events`] or
    /// of a transfer and were not returned yet. This runs nothing.
    #[must_use]
    pub fn take_unreported_events(&self) -> Vec<(String, DeviceEvent)> {
        let mut events = std::mem::take(
            &mut *self
                .unreported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let mut devices = self.device_values();
        devices.sort_by(|left, right| left.id().cmp(right.id()));
        for device in devices {
            let id = device.id();
            events.extend(
                device
                    .take_unreported_events()
                    .into_iter()
                    .map(|event| (id.to_owned(), event)),
            );
        }
        events
    }

    /// Runs everything that is due, in deadline order across all devices and
    /// connections; devices with the same deadline run in device-id order.
    ///
    /// Each event runs at its own deadline, and signals are propagated after
    /// every instant. One long clock step therefore has the same effect as many
    /// short ones. When more than [`MAX_CATCH_UP_INSTANTS`] instants are
    /// overdue, for example after the process was suspended, the rest of the
    /// pause is skipped: work that is still late becomes due now.
    ///
    /// `report` receives each event before the signals that it changes are
    /// propagated. No lock is held then or between two instants.
    ///
    /// # Errors
    /// Returns the first error of a device. It does not keep the other devices
    /// from running.
    pub fn run_due_events_with(
        &self,
        report: &mut dyn FnMut(&str, DeviceEvent),
    ) -> Result<(), DeviceError> {
        let mut run = DueRun::new(self, report);
        for _ in 0..MAX_CATCH_UP_INSTANTS {
            let Some(instant) = run.earliest() else {
                break;
            };
            run.run_instant(instant);
        }
        run.finish()
    }

    /// Returns the earliest pending device deadline.
    ///
    /// # Errors
    /// Returns an error when scheduler state cannot be inspected.
    pub fn next_event_deadline_ns(&self) -> Result<Option<u64>, DeviceError> {
        let router_deadline = self.router().and_then(|router| router.next_deadline_ns());
        self.device_values()
            .iter()
            .try_fold(router_deadline, |next, device| {
                let deadline = device.next_event_deadline_ns()?;
                Ok(match (next, deadline) {
                    (Some(left), Some(right)) => Some(left.min(right)),
                    (None, deadline) | (deadline, None) => deadline,
                })
            })
    }

    /// Lists devices in deterministic ID order.
    ///
    /// # Errors
    /// Returns an error when device state cannot be inspected.
    pub fn snapshots(&self) -> Result<Vec<DeviceSnapshot>, DeviceError> {
        let mut devices = self
            .device_values()
            .iter()
            .map(|device| {
                Ok(DeviceSnapshot {
                    id: device.id().to_owned(),
                    bus: device.bus_type().to_string(),
                    state: device.current_state()?,
                })
            })
            .collect::<Result<Vec<_>, DeviceError>>()?;
        devices.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(devices)
    }

    /// Lists all faults in deterministic device and fault ID order.
    ///
    /// # Errors
    /// Returns an error when fault state cannot be inspected.
    pub fn fault_snapshots(&self) -> Result<Vec<DeviceFaultSnapshot>, DeviceError> {
        let mut faults = Vec::new();
        for device in self.device_values() {
            faults.extend(
                device
                    .faults()?
                    .into_iter()
                    .map(|fault| DeviceFaultSnapshot {
                        device_id: device.id().to_owned(),
                        fault,
                    }),
            );
        }
        faults.sort_by(|left, right| {
            (&left.device_id, &left.fault.id).cmp(&(&right.device_id, &right.fault.id))
        });
        Ok(faults)
    }

    /// Lists register snapshots for one device.
    ///
    /// # Errors
    /// Returns an error for unknown devices or unavailable register state.
    pub fn registers(
        &self,
        device_id: &str,
    ) -> Result<Vec<crate::device::RegisterSnapshot>, DeviceError> {
        self.device(device_id)?.registers()
    }

    /// Returns one device's virtual time.
    ///
    /// # Errors
    /// Returns an error for an unknown device.
    pub fn virtual_time_ns(&self, device_id: &str) -> Result<u64, DeviceError> {
        Ok(self.device(device_id)?.virtual_time_ns())
    }

    fn device(&self, device_id: &str) -> Result<Arc<dyn Device>, DeviceError> {
        self.devices
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(device_id)
            .cloned()
            .ok_or_else(|| DeviceError::NotFound(device_id.to_owned()))
    }

    fn device_values(&self) -> Vec<Arc<dyn Device>> {
        self.devices
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.devices
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.devices
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }
}

/// One run over the due work. The current time is read once, so that a run on a
/// real-time clock has a fixed end.
struct DueRun<'a> {
    registry: &'a DeviceRegistry,
    /// Devices in device-id order, with their current time.
    devices: Vec<(Arc<dyn Device>, u64)>,
    router: Option<(Arc<SignalRouter>, u64)>,
    /// Due deadlines with the index of their device.
    due: BinaryHeap<Reverse<(u64, usize)>>,
    report: &'a mut dyn FnMut(&str, DeviceEvent),
    error: Option<DeviceError>,
}

impl<'a> DueRun<'a> {
    fn new(registry: &'a DeviceRegistry, report: &'a mut dyn FnMut(&str, DeviceEvent)) -> Self {
        let mut devices = registry
            .device_values()
            .into_iter()
            .map(|device| {
                let now = device.virtual_time_ns();
                (device, now)
            })
            .collect::<Vec<_>>();
        devices.sort_by(|(left, _), (right, _)| left.id().cmp(right.id()));
        let router = registry.router().map(|router| {
            let now = router.now_ns();
            (router, now)
        });
        let mut run = Self {
            registry,
            due: BinaryHeap::with_capacity(devices.len()),
            devices,
            router,
            report,
            error: None,
        };
        for index in 0..run.devices.len() {
            run.enqueue(index);
        }
        run
    }

    /// Notes the device's next deadline if it is due.
    fn enqueue(&mut self, index: usize) {
        let (device, now) = &self.devices[index];
        match device.next_event_deadline_ns() {
            Ok(Some(deadline)) if deadline <= *now => self.due.push(Reverse((deadline, index))),
            Ok(_) => {}
            Err(error) => self.fail(error),
        }
    }

    /// The earliest deadline that is due.
    fn earliest(&self) -> Option<u64> {
        let device = self.due.peek().map(|Reverse((deadline, _))| *deadline);
        let router = self
            .router
            .as_ref()
            .and_then(|(router, now)| router.next_deadline_ns().filter(|deadline| deadline <= now));
        device.into_iter().chain(router).min()
    }

    fn run_instant(&mut self, instant: u64) {
        let mut ran = Vec::new();
        while let Some(Reverse((deadline, index))) = self.due.peek().copied() {
            if deadline > instant {
                break;
            }
            self.due.pop();
            if ran.last() != Some(&index) {
                ran.push(index);
            }
        }
        ran.retain(|index| self.run_device(*index, instant));
        let changed = ran
            .iter()
            .map(|index| Arc::clone(&self.devices[*index].0))
            .collect::<Vec<_>>();
        let changed = changed.iter().map(|device| device.id()).collect::<Vec<_>>();
        self.settle(instant, Some(&changed), &mut ran);
        for index in ran {
            self.enqueue(index);
        }
    }

    /// Runs one device; `false` when it keeps failing and is left out.
    fn run_device(&mut self, index: usize, until_ns: u64) -> bool {
        let device = Arc::clone(&self.devices[index].0);
        // After an error, the second call returns the events that ran before it.
        for _ in 0..2 {
            match device.run_due_events_until(until_ns) {
                Ok(events) => {
                    for event in events {
                        (self.report)(device.id(), event);
                    }
                    return true;
                }
                Err(error) => self.fail(error),
            }
        }
        false
    }

    /// Propagates signals and adds the devices that this reaches to `reached`.
    fn settle(&mut self, instant: u64, changed: Option<&[&str]>, reached: &mut Vec<usize>) {
        let Some((router, now)) = self.router.clone() else {
            return;
        };
        let registry = self.registry;
        match router.settle_at(&|id| registry.device(id), instant.min(now), changed) {
            Ok(driven) => reached.extend(driven.into_iter().filter_map(|id| {
                self.devices
                    .binary_search_by(|(device, _)| device.id().cmp(id))
                    .ok()
            })),
            Err(error) => self.fail(error),
        }
    }

    /// Skips the part of a long pause that was not replayed, and runs what is
    /// due now.
    fn finish(mut self) -> Result<(), DeviceError> {
        if self.earliest().is_some() {
            for Reverse((_, index)) in std::mem::take(&mut self.due) {
                let (device, now) = &self.devices[index];
                if let Err(error) = device.skip_overdue_events(*now) {
                    self.fail(error);
                }
            }
            if let Some((router, now)) = &self.router {
                router.skip_overdue(*now);
            }
        }
        for index in 0..self.devices.len() {
            self.run_device(index, self.devices[index].1);
        }
        self.settle(u64::MAX, None, &mut Vec::new());
        self.error.map_or(Ok(()), Err)
    }

    /// Keeps the first error.
    fn fail(&mut self, error: DeviceError) {
        self.error.get_or_insert(error);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::device::{BusType, Device, DeviceError, DeviceTransfer};

    use super::DeviceRegistry;

    struct EchoDevice;

    impl Device for EchoDevice {
        fn id(&self) -> &'static str {
            "echo"
        }

        fn bus_type(&self) -> BusType {
            BusType::Spi
        }

        fn transfer(&self, request: &[u8]) -> Result<DeviceTransfer, DeviceError> {
            Ok(DeviceTransfer::response(request.to_vec()))
        }

        fn transfer_spi(
            &self,
            request: &[u8],
            _rx_length: usize,
            _wire: crate::device::SpiWireConfig,
        ) -> Result<DeviceTransfer, DeviceError> {
            self.transfer(request)
        }
    }

    #[test]
    fn replaces_only_a_registered_device() {
        struct SilentDevice;
        impl Device for SilentDevice {
            fn id(&self) -> &'static str {
                "echo"
            }
            fn bus_type(&self) -> BusType {
                BusType::Spi
            }
            fn transfer(&self, _request: &[u8]) -> Result<DeviceTransfer, DeviceError> {
                Ok(DeviceTransfer::response(Vec::new()))
            }
            fn transfer_spi(
                &self,
                request: &[u8],
                _rx_length: usize,
                _wire: crate::device::SpiWireConfig,
            ) -> Result<DeviceTransfer, DeviceError> {
                self.transfer(request)
            }
        }

        let registry = DeviceRegistry::new();
        assert!(matches!(
            registry.replace(Arc::new(EchoDevice)),
            Err(DeviceError::NotFound(id)) if id == "echo"
        ));
        registry.register(Arc::new(EchoDevice)).unwrap();
        registry.replace(Arc::new(SilentDevice)).unwrap();

        assert_eq!(registry.len(), 1);
        let response = registry.device("echo").unwrap().transfer(&[0x9f]).unwrap();
        assert!(response.response.is_empty());
    }

    #[test]
    fn routes_to_a_registered_device() {
        let registry = DeviceRegistry::new();
        registry
            .register(Arc::new(EchoDevice))
            .expect("device should register");

        let response = registry
            .transfer_spi("echo", &[0x9f], 0, crate::device::SpiWireConfig::default())
            .expect("transfer should succeed");

        assert_eq!(response.response, vec![0x9f]);
    }

    #[test]
    fn rejects_oversized_spi_and_i2c_length_fields() {
        let registry = DeviceRegistry::new();
        registry
            .register(Arc::new(EchoDevice))
            .expect("device should register");

        let spi = registry.transfer_spi(
            "echo",
            &[0x03],
            usize::MAX,
            crate::device::SpiWireConfig::default(),
        );
        assert!(matches!(spi, Err(DeviceError::InvalidRequest(_))));

        let i2c = registry.transfer_i2c(
            "echo",
            &[crate::device::I2cMessage {
                read: true,
                data: Vec::new(),
                read_length: u32::MAX as usize,
            }],
        );
        assert!(matches!(i2c, Err(DeviceError::InvalidRequest(_))));
    }

    #[test]
    fn reports_an_unknown_device() {
        let registry = DeviceRegistry::new();

        assert_eq!(
            registry.transfer_spi(
                "missing",
                &[0x9f],
                0,
                crate::device::SpiWireConfig::default()
            ),
            Err(DeviceError::NotFound("missing".to_owned()))
        );
    }
}
