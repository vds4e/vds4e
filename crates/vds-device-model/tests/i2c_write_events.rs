//! Register writes that drive the state machine of `generic-i2c-register`.

use std::{sync::Arc, time::Duration};

use vds_core::{
    clock::ManualClock,
    device::{Device, I2cMessage},
    event::DeviceEvent,
};
use vds_device_model::{DeviceModel, GenericI2cDevice};

const BME280: &str = include_str!("../../../device-models/examples/bosch-bme280/model/device.yaml");

/// Forced mode: writing `ctrl_meas` with mode 01 starts one conversion, which
/// sets `status.measuring`, ends after 10 ms and returns the mode to sleep.
const FORCED_MODE: &str = r"
schema_version: 1
flow: { id: forced, name: Forced mode, kind: device_behavior }
nodes:
  - { id: sleep, kind: device_behavior.initial_state, data: { state_name: sleep } }
  - id: measuring
    kind: device_behavior.state
    data:
      state_name: measuring
      entry_actions: [{ kind: set_register, register: status, value: 8, mask: 8 }]
      exit_actions:
        - { kind: set_register, register: status, value: 0, mask: 8 }
        - { kind: set_register, register: ctrl_meas, value: 0, mask: 3 }
        - { kind: set_register, register: temp_msb, value: 0x80 }
edges:
  - { id: start, kind: device_behavior.transition, source: sleep, target: measuring, data: { trigger_type: command, trigger: measure, guard_enabled: true, guard_register: ctrl_meas, guard_equals: 1, guard_mask: 3 } }
  - { id: done, kind: device_behavior.transition, source: measuring, target: sleep, data: { trigger: converted, delay_value: 10, delay_unit: ms } }
";

fn bme280() -> (GenericI2cDevice, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    let mut model = DeviceModel::from_yaml(BME280).unwrap();
    model.apply_behavior_flow(FORCED_MODE, ".").unwrap();
    let device = model.into_i2c_device_with_clock(clock.clone()).unwrap();
    (device, clock)
}

fn write(device: &GenericI2cDevice, data: &[u8]) -> Vec<DeviceEvent> {
    device
        .transfer_i2c(&[I2cMessage {
            read: false,
            data: data.to_vec(),
            read_length: 0,
        }])
        .expect("the write is acknowledged")
        .events
}

fn state(device: &GenericI2cDevice) -> String {
    device.current_state().unwrap().unwrap()
}

#[test]
fn a_forced_measurement_runs_one_conversion() {
    let (device, clock) = bme280();
    let events = write(&device, &[0xF4, 0x25]);
    assert!(matches!(
        events.as_slice(),
        [DeviceEvent::StateTransition { to_state, trigger, .. }]
            if to_state == "measuring" && trigger == "measure"
    ));
    assert_eq!(device.read_register("status").unwrap(), 0x08);
    assert_eq!(device.read_register("ctrl_meas").unwrap(), 0x25);

    clock.advance(Duration::from_millis(9)).unwrap();
    assert!(device.run_due_events().unwrap().is_empty());
    // A write during the conversion is acknowledged and starts nothing new.
    assert!(write(&device, &[0xF4, 0x25]).is_empty());
    clock.advance(Duration::from_millis(1)).unwrap();
    assert_eq!(device.run_due_events().unwrap().len(), 1);
    assert_eq!(state(&device), "sleep");
    assert_eq!(device.read_register("status").unwrap(), 0);
    assert_eq!(device.read_register("ctrl_meas").unwrap(), 0x24);
    assert_eq!(device.read_register("temp_msb").unwrap(), 0x80);

    assert_eq!(write(&device, &[0xF4, 0x25]).len(), 1);
}

#[test]
fn only_an_accepted_write_of_that_register_starts_it() {
    let (device, _) = bme280();
    // The guard rejects sleep mode; the write itself succeeds.
    assert!(write(&device, &[0xF4, 0x24]).is_empty());
    assert_eq!(device.read_register("ctrl_meas").unwrap(), 0x24);
    // Other registers and a bare register pointer send no event.
    assert!(write(&device, &[0xF5, 0x01]).is_empty());
    assert!(write(&device, &[0xF4]).is_empty());
    // The control API sets a register without acting as the bus.
    device.write_register(0xF4, 0x25).unwrap();
    assert_eq!(state(&device), "sleep");
}

#[test]
fn a_burst_sends_the_event_of_each_register_it_writes() {
    let (device, _) = bme280();
    assert_eq!(write(&device, &[0xF4, 0x25, 0xA0]).len(), 1);
    assert_eq!(state(&device), "measuring");
    assert_eq!(device.read_register("config").unwrap(), 0xA0);
}

#[test]
fn a_write_event_needs_a_writable_register_of_an_i2c_register_device() {
    let error = |yaml: &str| DeviceModel::from_yaml(yaml).unwrap_err().to_string();
    let read_only = BME280.replace(
        "    - name: status\n",
        "    - name: status\n      write_event: measure\n",
    );
    assert!(error(&read_only).contains("writable register"));
    let spi = "schema_version: 1\ndevice: { id: s, name: S, bus: spi, model: generic-spi-command, commands: [{ name: PING, opcode: 0, response: [0] }], registers: [{ name: R, address: 0, width_bits: 8, reset_value: 0, access: rw, write_event: go }] }";
    assert!(error(spi).contains("only by generic-i2c-register"));
    let ethernet = "schema_version: 1\ndevice: { id: e, name: E, bus: ethernet, model: generic-ethernet-host, ethernet: { mac: '02:56:44:53:00:01', ipv4: 192.0.2.2 }, commands: [], registers: [{ name: R, address: 0, width_bits: 8, reset_value: 0, access: rw, write_event: go }] }";
    assert!(error(ethernet).contains("only by generic-i2c-register"));
}

#[test]
fn a_burst_that_fails_later_reports_the_earlier_state_change_next() {
    let (device, _) = bme280();
    let burst = |data: &[u8]| {
        device.transfer_i2c(&[I2cMessage {
            read: false,
            data: data.to_vec(),
            read_length: 0,
        }])
    };
    // 0xF7 is read-only; the bytes before it have been written.
    assert!(burst(&[0xF4, 0x25, 0xA0, 0x00, 0x00]).is_err());
    assert_eq!(state(&device), "measuring");
    let events = write(&device, &[0xF5, 0x00]);
    assert!(matches!(
        events.as_slice(),
        [DeviceEvent::StateTransition { to_state, .. }] if to_state == "measuring"
    ));
}

#[test]
fn register_snapshots_name_the_event_of_a_write() {
    let (device, _) = bme280();
    let events = device
        .registers()
        .unwrap()
        .into_iter()
        .filter_map(|register| Some((register.name, register.write_event?)))
        .collect::<Vec<_>>();
    assert_eq!(events, [("ctrl_meas".to_owned(), "measure".to_owned())]);
}
