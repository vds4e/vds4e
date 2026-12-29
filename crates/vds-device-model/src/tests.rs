use std::{sync::Arc, time::Duration};

use vds_core::{
    clock::ManualClock,
    device::{Device, DeviceError, TimingErrorCode},
    event::DeviceEvent,
};

use super::{DeviceModel, GenericSpiDevice};

const READ_ID: &[u8] = &[0x9f];
const READ_STATUS: &[u8] = &[0x03, 0x00];
const READ_CONTROL: &[u8] = &[0x03, 0x01];
const WRITE_CONTROL: &[u8] = &[0x02, 0x01, 0x5a];

/// A device whose register write takes 10 ms, with `extra` model sections.
fn device(extra: &str) -> (GenericSpiDevice, Arc<ManualClock>) {
    let yaml = format!(
        r"
schema_version: 1
device:
  id: flash
  name: Flash
  bus: spi
  model: generic-spi-command
  commands:
    - {{ name: READ_ID, opcode: 0x9F, response: [0xEF, 0x40, 0x18] }}
    - {{ name: START, opcode: 0x10, response: [], event: start }}
    - {{ name: READ_REGISTER, opcode: 0x03, operation: register_read, address_bytes: 1 }}
    - {{ name: WRITE_REGISTER, opcode: 0x02, operation: register_write, address_bytes: 1, timing: {{ latency_us: 10000, busy_during_operation: true }} }}
  busy: {{ register_address: 0, mask: 1 }}
  registers:
    - {{ name: STATUS, address: 0, width_bits: 8, reset_value: 0, access: ro }}
    - {{ name: CONTROL, address: 1, width_bits: 8, reset_value: 0x12, access: rw }}
{extra}"
    );
    let clock = Arc::new(ManualClock::default());
    let device = DeviceModel::from_yaml(&yaml)
        .expect("model should parse")
        .into_spi_device_with_clock(clock.clone())
        .expect("device should build");
    (device, clock)
}

fn send(device: &GenericSpiDevice, request: &[u8]) -> Vec<u8> {
    device.transfer(request).unwrap().response
}

fn run_for(device: &GenericSpiDevice, clock: &ManualClock, milliseconds: u64) -> Vec<DeviceEvent> {
    clock.advance(Duration::from_millis(milliseconds)).unwrap();
    device.run_due_events().unwrap()
}

#[test]
fn a_slow_write_keeps_the_device_busy_until_its_deadline() {
    let (device, clock) = device("");
    assert!(send(&device, WRITE_CONTROL).is_empty());
    assert_eq!(send(&device, READ_STATUS), [1]);
    assert!(matches!(
        device.transfer(WRITE_CONTROL),
        Err(DeviceError::Timing(failure)) if failure.code == TimingErrorCode::DeviceBusy
    ));
    assert!(run_for(&device, &clock, 9).is_empty());
    assert_eq!(send(&device, READ_CONTROL), [0x12]);
    assert!(matches!(
        run_for(&device, &clock, 1).as_slice(),
        [DeviceEvent::OperationCompleted {
            started_at_ns: 0,
            completed_at_ns: 10_000_000,
            ..
        }]
    ));
    assert_eq!(send(&device, READ_CONTROL), [0x5a]);
    assert_eq!(send(&device, READ_STATUS), [0]);
}

#[test]
fn states_follow_time_and_commands_and_a_reset_cancels_the_write() {
    let (device, clock) = device(
        r"
  state_machine:
    initial_state: resetting
    states:
      resetting:
        transitions: [{ event: reset_complete, target: ready }]
        delayed_events: [{ event: reset_complete, delay_us: 5000 }]
      ready:
        exit_actions: [{ set_register: { name: CONTROL, value: 0x34 } }]
        transitions: [{ event: write_started, target: busy, guard: { register: { name: STATUS, mask: 1, equals: 0 } } }]
      busy:
        transitions: [{ event: operation_completed, target: ready }]
",
    );
    let state = || device.current_state().unwrap().unwrap();
    assert!(run_for(&device, &clock, 4).is_empty());
    assert_eq!(state(), "resetting");
    assert_eq!(run_for(&device, &clock, 1).len(), 1);
    assert_eq!(state(), "ready");

    send(&device, WRITE_CONTROL);
    assert_eq!(state(), "busy");
    assert_eq!(send(&device, READ_CONTROL), [0x34]);
    run_for(&device, &clock, 10);
    assert_eq!(state(), "ready");
    assert_eq!(send(&device, READ_CONTROL), [0x5a]);

    send(&device, WRITE_CONTROL);
    device.reset().unwrap();
    assert_eq!(state(), "resetting");
    run_for(&device, &clock, 5);
    assert_eq!(state(), "ready");
    assert!(run_for(&device, &clock, 5).is_empty());
    assert_eq!(send(&device, READ_CONTROL), [0x12]);
}

#[test]
fn faults_change_responses_and_registers_as_declared() {
    let (device, clock) = device(
        r"
  faults:
    - { id: corrupt, target: { command: READ_ID }, trigger: { every_nth: 2 }, action: { type: corrupt_response, xor_mask: 1 } }
    - { id: delay, target: { command: READ_ID }, trigger: { first_n: 1 }, action: { type: delay, duration_ms: 5 } }
    - { id: force, target: { command: READ_REGISTER, register: STATUS }, trigger: always, action: { type: force_register_value, value: 90 } }
    - { id: stuck, target: { command: WRITE_REGISTER, register: CONTROL }, trigger: always, action: { type: stuck_at, value: 240, mask: 240 } }
",
    );
    assert_eq!(send(&device, READ_ID), [0xef, 0x40, 0x18]);
    assert_eq!(send(&device, READ_ID), [0xee, 0x41, 0x19]);
    assert!(run_for(&device, &clock, 4).is_empty());
    assert!(matches!(
        run_for(&device, &clock, 1).as_slice(),
        [DeviceEvent::FaultDelayCompleted {
            completed_at_ns: 5_000_000,
            ..
        }]
    ));
    assert_eq!(send(&device, READ_STATUS), [90]);
    send(&device, &[0x02, 0x01, 0x05]);
    run_for(&device, &clock, 10);
    assert_eq!(send(&device, READ_CONTROL), [0xf5]);
}

#[test]
fn a_reset_restarts_the_count_of_a_fault_that_is_not_persistent() {
    for (persistent, first_byte) in [(false, 0xef), (true, 0xee)] {
        let (device, _) = device(&format!(
            "  faults: [{{ id: counted, persistent: {persistent}, target: {{ command: READ_ID }}, trigger: {{ operation_count: 2 }}, action: {{ type: corrupt_response, xor_mask: 1 }} }}]\n"
        ));
        send(&device, READ_ID);
        device.reset().unwrap();
        assert_eq!(send(&device, READ_ID)[0], first_byte);
    }
}

#[test]
fn signal_ports_follow_register_bits_states_and_logic() {
    let (device, _) = device(
        r"
  state_machine:
    initial_state: idle
    states: { idle: { transitions: [{ event: start, target: ready }] }, ready: {} }
  signals: { outputs: [{ name: bit, type: bool }, { name: state, type: bool }, { name: both, type: bool }, { name: inverted, type: bool }] }
  signal_bindings:
    - { signal: bit, source: { register: CONTROL, bit: 3 } }
    - { signal: state, source: { state: { equals: ready } } }
    - { signal: both, source: { and: [{ register: CONTROL, bit: 3 }, { state: { equals: ready } }] } }
    - { signal: inverted, source: { not: { register: CONTROL, bit: 3 } } }
",
    );
    let levels = || {
        let outputs = device.signal_outputs().unwrap();
        outputs.iter().map(|level| level.value).collect::<Vec<_>>()
    };
    assert_eq!(levels(), [false, false, false, true]);
    device.write_register(1, 0x08).unwrap();
    assert_eq!(levels(), [true, false, false, false]);
    send(&device, &[0x10]);
    assert_eq!(levels(), [true, true, true, false]);
}
