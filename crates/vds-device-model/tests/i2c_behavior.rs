//! Behavior flows on `generic-i2c-register` devices.

use std::{sync::Arc, time::Duration};

use vds_core::{
    clock::ManualClock,
    device::{Device, I2cMessage},
    event::DeviceEvent,
};
use vds_device_model::{DeviceModel, GenericI2cDevice, ModelError};

const MODEL: &str = r"
schema_version: 1
device:
  id: sensor
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: { register_address_bytes: 1, auto_increment: true }
  signals: { outputs: [{ name: warm, type: bool }] }
  signal_bindings: [{ signal: warm, source: { state: { equals: warm } } }]
  commands: []
  registers:
    - { name: TEMP, address: 0x10, width_bits: 8, reset_value: 0x00, access: ro }
    - { name: ENABLE, address: 0x11, width_bits: 8, reset_value: 0x01, access: rw }
  faults:
    - { id: stuck, enabled: false, target: { command: i2c_read, register: TEMP }, trigger: always, action: { type: stuck_at, value: 0x55 } }
";

fn flow(guard: bool) -> String {
    let edge = |id: &str, source: &str, target: &str| {
        format!(
            "  - {{ id: {id}, kind: device_behavior.transition, source: {source}, target: {target}, data: {{ trigger: tick, delay_value: 1, delay_unit: s, guard_enabled: {guard}, guard_register: ENABLE, guard_equals: 1 }} }}\n"
        )
    };
    let node = |id: &str, kind: &str, value: u8| {
        format!(
            "  - {{ id: {id}, kind: device_behavior.{kind}, data: {{ state_name: {id}, entry_actions: [{{ kind: set_register, register: TEMP, value: {value} }}] }} }}\n"
        )
    };
    format!(
        "schema_version: 1\nflow: {{ id: f, name: F, kind: device_behavior }}\nnodes:\n{}{}edges:\n{}{}",
        node("cold", "initial_state", 25),
        node("warm", "state", 26),
        edge("up", "cold", "warm"),
        edge("down", "warm", "cold"),
    )
}

fn sensor(guard: bool) -> (GenericI2cDevice, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    let mut model = DeviceModel::from_yaml(MODEL).expect("model should load");
    model
        .apply_behavior_flow(&flow(guard), ".")
        .expect("flow should compile");
    let device = model
        .into_i2c_device_with_clock(clock.clone())
        .expect("device should build");
    (device, clock)
}

fn second(clock: &ManualClock) {
    clock.advance(Duration::from_secs(1)).unwrap();
}

fn read_temp(device: &GenericI2cDevice) -> (u8, Vec<DeviceEvent>) {
    let transfer = device
        .transfer_i2c(&[
            I2cMessage {
                read: false,
                data: vec![0x10],
                read_length: 0,
            },
            I2cMessage {
                read: true,
                data: Vec::new(),
                read_length: 1,
            },
        ])
        .expect("transfer should succeed");
    (transfer.reads[0][0], transfer.events)
}

#[test]
fn a_scheduled_transition_changes_the_register_every_second() {
    let (device, clock) = sensor(false);
    assert_eq!(device.current_state().unwrap().as_deref(), Some("cold"));
    assert_eq!(
        device.next_event_deadline_ns().unwrap(),
        Some(1_000_000_000)
    );
    assert_eq!(read_temp(&device).0, 25);

    clock.advance(Duration::from_millis(999)).unwrap();
    assert!(device.run_due_events().unwrap().is_empty());
    clock.advance(Duration::from_millis(1)).unwrap();
    assert!(matches!(
        device.run_due_events().unwrap().as_slice(),
        [DeviceEvent::StateTransition { from_state, to_state, .. }]
            if from_state == "cold" && to_state == "warm"
    ));
    assert_eq!(read_temp(&device).0, 26);
    assert!(device.signal_outputs().unwrap()[0].value);

    // Without a pump, the next transfer applies what became due.
    second(&clock);
    let (value, events) = read_temp(&device);
    assert_eq!(value, 25);
    assert_eq!(events.len(), 1);
    assert!(!device.signal_outputs().unwrap()[0].value);
}

#[test]
fn reset_returns_to_the_initial_state_and_restarts_its_timer() {
    let (device, clock) = sensor(false);
    second(&clock);
    device.run_due_events().unwrap();
    clock.advance(Duration::from_millis(400)).unwrap();

    assert_eq!(device.reset().unwrap().len(), 1);
    assert_eq!(device.current_state().unwrap().as_deref(), Some("cold"));
    assert_eq!(read_temp(&device).0, 25);
    assert_eq!(
        device.next_event_deadline_ns().unwrap(),
        Some(2_400_000_000)
    );
}

#[test]
fn a_stuck_register_ignores_state_actions() {
    let (device, clock) = sensor(false);
    device.set_fault_enabled("stuck", true).unwrap();
    assert_eq!(read_temp(&device).0, 0x55);
    device.set_fault_enabled("stuck", false).unwrap();
    second(&clock);
    device.run_due_events().unwrap();
    assert_eq!(device.current_state().unwrap().as_deref(), Some("warm"));
    assert_eq!(device.read_register("TEMP").unwrap(), 0x55);
}

#[test]
fn a_rejected_guard_keeps_the_state_without_failing_the_transfer() {
    let (device, clock) = sensor(true);
    device.write_register(0x11, 0).unwrap();
    second(&clock);
    let (value, events) = read_temp(&device);
    assert_eq!(value, 25);
    assert!(events.is_empty());
    assert_eq!(device.current_state().unwrap().as_deref(), Some("cold"));
}

#[test]
fn only_the_first_of_two_simultaneous_events_leaves_the_state() {
    let (_, clock) = sensor(false);
    let twice = flow(false).replace(
        "edges:\n",
        "edges:\n  - { id: other, kind: device_behavior.transition, source: cold, target: warm, data: { trigger: other, delay_value: 1, delay_unit: s } }\n",
    );
    let mut model = DeviceModel::from_yaml(MODEL).unwrap();
    model.apply_behavior_flow(&twice, ".").unwrap();
    let device = model.into_i2c_device_with_clock(clock.clone()).unwrap();
    second(&clock);
    assert_eq!(device.run_due_events().unwrap().len(), 1);
    assert_eq!(device.current_state().unwrap().as_deref(), Some("warm"));
}

#[test]
fn runtimes_without_behavior_support_reject_a_flow() {
    let mut model = DeviceModel::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../device-models/examples/atmel-at24c256/model/device.yaml"),
    )
    .unwrap();
    assert!(matches!(
        model.apply_behavior_flow(&flow(false), "."),
        Err(ModelError::BehaviorFlow(message)) if message.contains("at24c-eeprom")
    ));
}

/// Builds a flow of `cold` and `warm` connected by signal nodes.
fn signal_flow(nodes: &str, edges: &[(&str, &str)]) -> String {
    let edges = edges.iter().fold(String::new(), |yaml, (source, target)| {
        yaml + &format!(
            "  - {{ id: {source}-{target}, kind: device_behavior.signal, source: {source}, target: {target}, targetHandle: in }}\n"
        )
    });
    format!(
        r"
schema_version: 1
flow: {{ id: f, name: F, kind: device_behavior }}
nodes:
  - {{ id: cold, kind: device_behavior.initial_state, data: {{ state_name: cold, entry_actions: [{{ kind: set_register, register: TEMP, value: 25 }}] }} }}
  - {{ id: warm, kind: device_behavior.state, data: {{ state_name: warm, entry_actions: [{{ kind: set_register, register: TEMP, value: 26 }}] }} }}
{nodes}edges:
{edges}"
    )
}

fn signal_sensor(flow: &str) -> Result<(GenericI2cDevice, Arc<ManualClock>), ModelError> {
    let clock = Arc::new(ManualClock::default());
    let mut model = DeviceModel::from_yaml(MODEL)?;
    model.apply_behavior_flow(flow, ".")?;
    Ok((model.into_i2c_device_with_clock(clock.clone())?, clock))
}

fn timing(id: &str, kind: &str, seconds: u64) -> String {
    format!(
        "  - {{ id: {id}, kind: device_behavior.{kind}, data: {{ duration: {seconds}, unit: s }} }}\n"
    )
}

#[test]
fn timing_nodes_start_states() {
    for kind in ["timer", "delay", "timeout", "interval"] {
        let nodes = timing("up", kind, 1) + &timing("down", kind, 2);
        let flow = signal_flow(
            &nodes,
            &[
                ("cold", "up"),
                ("up", "warm"),
                ("warm", "down"),
                ("down", "cold"),
            ],
        );
        let (device, clock) = signal_sensor(&flow).unwrap();
        assert_eq!(read_temp(&device).0, 25, "{kind}");
        for expected in [26, 26, 25, 26] {
            second(&clock);
            device.run_due_events().unwrap();
            assert_eq!(read_temp(&device).0, expected, "{kind}");
        }
    }
}

#[test]
fn a_chain_of_timers_adds_up_and_a_shared_timer_serves_every_state() {
    let nodes = timing("first", "timer", 1) + &timing("second", "timer", 1);
    let flow = signal_flow(
        &nodes,
        &[("cold", "first"), ("first", "second"), ("second", "warm")],
    );
    let (device, clock) = signal_sensor(&flow).unwrap();
    second(&clock);
    assert!(device.run_due_events().unwrap().is_empty());
    second(&clock);
    assert!(matches!(
        device.run_due_events().unwrap().as_slice(),
        [DeviceEvent::StateTransition { to_state, trigger, .. }]
            if to_state == "warm" && trigger == "signal:second"
    ));

    let flow = signal_flow(
        &timing("shared", "timer", 1),
        &[("cold", "shared"), ("warm", "shared"), ("shared", "warm")],
    );
    let (device, clock) = signal_sensor(&flow).unwrap();
    for _ in 0..3 {
        second(&clock);
        assert_eq!(device.run_due_events().unwrap().len(), 1);
        assert_eq!(device.current_state().unwrap().as_deref(), Some("warm"));
    }
}

#[test]
fn a_false_signal_does_not_start_a_state() {
    let nodes = format!(
        "  - {{ id: inverse, kind: device_behavior.logical_not }}\n{}",
        timing("wait", "delay", 1)
    );
    let flow = signal_flow(
        &nodes,
        &[("cold", "inverse"), ("inverse", "wait"), ("wait", "warm")],
    );
    let (device, clock) = signal_sensor(&flow).unwrap();
    second(&clock);
    assert!(device.run_due_events().unwrap().is_empty());
    assert_eq!(device.current_state().unwrap().as_deref(), Some("cold"));
}

#[test]
fn ambiguous_or_immediate_state_starts_are_refused() {
    let refusal = |nodes: &str, edges: &[(&str, &str)]| {
        signal_sensor(&signal_flow(nodes, edges))
            .err()
            .expect("flow should be refused")
            .to_string()
    };
    let timer = timing("timer", "timer", 1);
    assert!(
        refusal(
            &timer,
            &[("cold", "timer"), ("timer", "warm"), ("timer", "cold")]
        )
        .contains("more than one state")
    );
    assert!(
        refusal(
            "  - { id: inverse, kind: device_behavior.logical_not }\n",
            &[("cold", "inverse"), ("inverse", "warm")]
        )
        .contains("only timing nodes")
    );
    assert!(
        refusal(&timing("timer", "interval", 0), &[("cold", "timer")])
            .contains("positive duration")
    );
}
