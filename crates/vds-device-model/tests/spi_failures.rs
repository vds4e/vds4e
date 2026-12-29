//! What an SPI flash keeps and reports when a transfer or due work fails.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use vds_core::{
    clock::ManualClock,
    device::{Device, DeviceError, SpiWireConfig},
    event::{DeviceEvent, MAX_EVENTS_PER_INSTANT},
    registry::DeviceRegistry,
};
use vds_device_model::{DeviceModel, GenericSpiDevice};

const PROGRAM: u8 = 0x02;
const READ: u8 = 0x03;
const READ_STATUS: u8 = 0x05;
const ERASE: u8 = 0x20;
const READ_ID: u8 = 0x9F;

fn flash(state_machine: &str, faults: &str, clock: &Arc<ManualClock>) -> GenericSpiDevice {
    let yaml = format!(
        r"
schema_version: 1
device:
  id: flash
  name: Flash
  bus: spi
  model: generic-spi-command
  memory: {{ size_bytes: 1024, page_size_bytes: 256, sector_size_bytes: 512, erased_value: 0xFF }}
  busy: {{ register_address: 0, mask: 1 }}
  commands:
    - {{ name: READ_ID, opcode: 0x9F, response: [0x20, 0xBA] }}
    - {{ name: READ_STATUS, opcode: 0x05, operation: register_read, register: STATUS }}
    - {{ name: READ, opcode: 0x03, operation: memory_read, address_bytes: 3 }}
    - {{ name: PROGRAM, opcode: 0x02, operation: page_program, address_bytes: 3, timing: {{ latency_us: 50, busy_during_operation: true }} }}
    - {{ name: ERASE, opcode: 0x20, operation: sector_erase, address_bytes: 3, timing: {{ latency_us: 50, busy_during_operation: true }} }}
  registers:
    - {{ name: STATUS, address: 0, width_bits: 8, reset_value: 0, access: ro }}
    - {{ name: CONTROL, address: 1, width_bits: 8, reset_value: 0, access: rw }}
  state_machine:
{state_machine}
  faults: {faults}
"
    );
    DeviceModel::from_yaml(&yaml)
        .unwrap()
        .into_spi_device_with_clock(clock.clone())
        .unwrap()
}

/// Programs 0x0F, then starts `command`, which ends at the same instant at which
/// the behavior in the `armed` state starts to loop.
fn run_into_loop(armed: &str, command: &[u8], expected: u8) {
    let states = format!(
        r"
    initial_state: idle
    states:
      idle: {{ transitions: [{{ event: operation_completed, target: armed }}] }}
      armed: {armed}
      left:
        transitions: [{{ event: flip, target: right }}, {{ event: operation_completed, target: left }}]
        delayed_events: [{{ event: flip, delay_us: 0 }}]
      right:
        transitions: [{{ event: flip, target: left }}, {{ event: operation_completed, target: right }}]
        delayed_events: [{{ event: flip, delay_us: 0 }}]
"
    );
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    registry
        .register(Arc::new(flash(&states, "[]", &clock)))
        .unwrap();
    let send = |request: &[u8]| {
        registry
            .transfer_spi("flash", request, 0, SpiWireConfig::default())
            .unwrap()
            .response
    };
    send(&[PROGRAM, 0, 0, 0, 0x0F]);
    clock.advance(Duration::from_micros(50)).unwrap();
    registry.run_due_events().unwrap();
    assert_eq!(send(&[READ, 0, 0, 0, 0]), [0x0F]);

    send(command);
    assert_eq!(send(&[READ_STATUS]), [1]);
    clock.advance(Duration::from_micros(50)).unwrap();
    let error = registry.run_due_events().unwrap_err();
    assert_eq!(error.code(), "timing_error", "{error}");
    assert_eq!(registry.read_register("flash", "STATUS").unwrap(), 0);
    assert_eq!(send(&[READ_STATUS]), [0]);
    assert_eq!(send(&[READ, 0, 0, 0, 0]), [expected]);
    registry.run_due_events().unwrap();
}

#[test]
fn flash_work_completes_at_the_instant_of_an_endless_loop() {
    let program = [PROGRAM, 0, 0, 0, 0xF0];
    let erase = [ERASE, 0, 0, 0];
    // The flash work is due between the start of the loop and its end.
    let during = "{ transitions: [{ event: start, target: left }, { event: operation_completed, target: armed }], delayed_events: [{ event: start, delay_us: 50 }] }";
    // The limit is reached while the flash work of that instant still waits.
    let mut before = "{ transitions: [{ event: start, target: left }, { event: operation_completed, target: armed }, { event: tick, target: armed, guard: { register: { name: CONTROL, equals: 1 } } }], delayed_events: [".to_owned();
    for _ in 0..=MAX_EVENTS_PER_INSTANT {
        before.push_str("{ event: tick, delay_us: 50 }, ");
    }
    write!(before, "{{ event: start, delay_us: 50 }}] }}").unwrap();
    for armed in [during, before.as_str()] {
        run_into_loop(armed, &program, 0x00);
        run_into_loop(armed, &erase, 0xFF);
    }
}

const TIMED: &str = r"
    initial_state: resetting
    states:
      resetting:
        transitions: [{ event: ready, target: ready }]
        delayed_events: [{ event: ready, delay_us: 10 }]
      ready: {}
";

#[test]
fn a_rejected_transfer_keeps_the_events_that_ran_before_it() {
    let clock = Arc::new(ManualClock::default());
    let faults =
        "[{ id: broken, target: { command: READ_ID }, trigger: always, action: { type: drop } }]";
    let device = flash(TIMED, faults, &clock);
    clock.advance(Duration::from_micros(10)).unwrap();
    assert!(matches!(
        device.transfer(&[READ_ID]),
        Err(DeviceError::Fault(_))
    ));
    let next = device.transfer(&[READ_STATUS]).unwrap();
    assert!(matches!(
        next.events.as_slice(),
        [DeviceEvent::StateTransition { .. }]
    ));
    assert!(device.transfer(&[READ_STATUS]).unwrap().events.is_empty());
}
