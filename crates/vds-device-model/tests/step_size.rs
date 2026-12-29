//! Scheduled behavior does not depend on how far one step moves the clock.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use vds_core::{
    clock::ManualClock,
    device::{Device, I2cMessage},
    event::{DeviceEvent, MAX_CATCH_UP_INSTANTS},
    registry::DeviceRegistry,
    topology::{SignalPhase, SignalTransition, Topology},
};
use vds_device_model::{DeviceModel, GenericI2cDevice};

const MS: u64 = 1_000_000;

/// A sensor that alternates between `cold` and `warm`. Leaving `cold` cancels
/// `never`, which is due 1 us later.
fn model(id: &str, cold_us: u64, warm_us: u64) -> String {
    format!(
        r"
schema_version: 1
device:
  id: {id}
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: {{ register_address_bytes: 1, auto_increment: true }}
  signals: {{ outputs: [{{ name: warm, type: bool }}] }}
  signal_bindings: [{{ signal: warm, source: {{ state: {{ equals: warm }} }} }}]
  commands: []
  registers:
    - {{ name: TEMP, address: 0x10, width_bits: 8, reset_value: 0, access: ro }}
  state_machine:
    initial_state: cold
    states:
      cold:
        entry_actions: [{{ set_register: {{ name: TEMP, value: 25 }} }}]
        transitions: [{{ event: heat, target: warm }}, {{ event: never, target: cold }}]
        delayed_events: [{{ event: never, delay_us: {never} }}, {{ event: heat, delay_us: {cold_us} }}]
      warm:
        entry_actions: [{{ set_register: {{ name: TEMP, value: 26 }} }}]
        transitions: [{{ event: cool, target: cold }}]
        delayed_events: [{{ event: cool, delay_us: {warm_us} }}]
",
        never = cold_us + 1,
    )
}

fn sensor(id: &str, cold_us: u64, warm_us: u64, clock: &Arc<ManualClock>) -> GenericI2cDevice {
    build(&model(id, cold_us, warm_us), clock)
}

fn build(yaml: &str, clock: &Arc<ManualClock>) -> GenericI2cDevice {
    DeviceModel::from_yaml(yaml)
        .unwrap()
        .into_i2c_device_with_clock(clock.clone())
        .unwrap()
}

type Trace = (
    Vec<(String, DeviceEvent)>,
    Vec<SignalTransition>,
    Vec<Option<String>>,
    Option<u64>,
);

/// Runs two sensors wired to a GPIO bank for 100 ms in steps of `step_ms`.
fn run(step_ms: u64) -> Trace {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    for (id, cold, warm) in [("fast", 3_000, 4_000), ("slow", 7_000, 7_000)] {
        registry
            .register(Arc::new(sensor(id, cold, warm, &clock)))
            .unwrap();
    }
    let bank = r"
schema_version: 1
device:
  id: bank
  name: Bank
  bus: gpio
  model: generic-gpio-bank
  commands: []
  gpio: { lines: [{ offset: 0, name: A, direction: output }, { offset: 1, name: B, direction: output }] }
";
    registry
        .register(Arc::new(
            DeviceModel::from_yaml(bank)
                .unwrap()
                .into_gpio_device()
                .unwrap(),
        ))
        .unwrap();
    let topology = Topology::from_yaml(
        "schema_version: 1\nconnections:\n  - { from: fast.warm, to: bank.A }\n  - { from: slow.warm, to: bank.B, delay_ns: 2500000 }\n",
    )
    .unwrap();
    registry.attach_topology(&topology, clock.clone()).unwrap();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&steps);
    registry.set_signal_observer(Arc::new(move |step| {
        sink.lock().unwrap().push(step.clone());
    }));

    let mut events = Vec::new();
    for _ in 0..100 / step_ms {
        clock.advance(Duration::from_millis(step_ms)).unwrap();
        events.extend(registry.run_due_events().unwrap());
    }
    let states = ["fast", "slow"]
        .map(|id| registry.current_state(id).unwrap())
        .to_vec();
    let steps = steps.lock().unwrap().clone();
    (
        events,
        steps,
        states,
        registry.next_event_deadline_ns().unwrap(),
    )
}

#[test]
fn one_long_step_equals_many_short_ones_across_devices_and_topology() {
    let short = run(1);
    // 14 cycles of 7 ms with two changes each, and 14 changes 7 ms apart.
    assert_eq!(short.0.len(), 28 + 14);
    assert_eq!(run(100), short);
    assert_eq!(run(20), short);
}

fn time(event: &DeviceEvent) -> u64 {
    match event {
        DeviceEvent::StateTransition {
            virtual_time_ns, ..
        } => *virtual_time_ns,
        other => panic!("unexpected event {other:?}"),
    }
}

#[test]
fn an_interval_repeats_within_one_step_without_drifting() {
    let flow = r"
schema_version: 1
flow: { id: f, name: F, kind: device_behavior }
nodes:
  - { id: cold, kind: device_behavior.initial_state, data: { state_name: cold } }
  - { id: tick, kind: device_behavior.interval, data: { duration: 10, unit: ms } }
edges:
  - { id: a, kind: device_behavior.signal, source: cold, target: tick, targetHandle: in }
  - { id: b, kind: device_behavior.signal, source: tick, target: cold, targetHandle: in }
";
    let clock = Arc::new(ManualClock::default());
    let mut model = DeviceModel::from_yaml(
        "schema_version: 1\ndevice: { id: s, name: S, bus: i2c, model: generic-i2c-register, i2c: {}, commands: [], registers: [] }",
    )
    .unwrap();
    model.apply_behavior_flow(flow, ".").unwrap();
    let device = model.into_i2c_device_with_clock(clock.clone()).unwrap();

    clock.advance(Duration::from_millis(35)).unwrap();
    let times = device
        .run_due_events()
        .unwrap()
        .iter()
        .map(time)
        .collect::<Vec<_>>();
    assert_eq!(times, [10 * MS, 20 * MS, 30 * MS]);
    assert_eq!(device.next_event_deadline_ns().unwrap(), Some(40 * MS));
}

#[test]
fn an_endless_loop_at_one_instant_is_an_error_and_ends() {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    let yaml = model("loop", 0, 0).replace("{ event: never, delay_us: 1 }, ", "");
    registry.register(Arc::new(build(&yaml, &clock))).unwrap();
    let error = registry.run_due_events().unwrap_err().to_string();
    assert!(error.contains("without virtual time advancing"), "{error}");
    // The loop is dropped, so it cannot fail every later transaction. What ran
    // before the error is reported once.
    clock.advance(Duration::from_secs(1)).unwrap();
    assert!(!registry.run_due_events().unwrap().is_empty());
    assert!(registry.run_due_events().unwrap().is_empty());
}

#[test]
fn a_long_pause_is_skipped_instead_of_replayed() {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    registry
        .register(Arc::new(sensor("a", 1_000, 1_000, &clock)))
        .unwrap();
    registry
        .register(Arc::new(sensor("b", 1_500, 1_500, &clock)))
        .unwrap();
    clock.advance(Duration::from_secs(3_600)).unwrap();
    let now = 3_600_000 * MS;
    let events = registry.run_due_events().unwrap();
    assert!(events.len() <= 2 * MAX_CATCH_UP_INSTANTS + 2);
    assert_eq!(time(&events.last().unwrap().1), now);
    // Both devices go on from now and keep their distance.
    let next = registry.next_event_deadline_ns().unwrap().unwrap();
    assert!(next > now && next <= now + MS, "{next}");
    clock.advance(Duration::from_millis(6)).unwrap();
    let after = registry.run_due_events().unwrap().len();
    assert_eq!(after, 6 + 4);

    // A device that a transfer already brought up to date is not moved again.
    clock.advance(Duration::from_secs(3_600)).unwrap();
    let now = 2 * now + 6 * MS;
    registry
        .transfer_i2c(
            "a",
            &[I2cMessage {
                read: true,
                data: Vec::new(),
                read_length: 1,
            }],
        )
        .unwrap();
    registry.run_due_events().unwrap();
    let next = registry.next_event_deadline_ns().unwrap().unwrap();
    assert!(next > now && next <= now + MS, "{next}");
    clock.advance(Duration::from_millis(6)).unwrap();
    assert_eq!(registry.run_due_events().unwrap().len(), 6 + 4);

    // A single device behaves the same when a transfer finds it overdue.
    let device = sensor("c", 1_000, 1_000, &clock);
    clock.advance(Duration::from_secs(3_600)).unwrap();
    assert!(device.run_due_events().unwrap().len() <= MAX_CATCH_UP_INSTANTS + 1);
    let next = device.next_event_deadline_ns().unwrap().unwrap();
    assert_eq!(next, now + 6 * MS + 3_600_000 * MS + MS);
}

/// A device with an Interval of `interval_us` that changes its state after 100 ms.
fn ticking(id: &str, interval_us: u64, clock: &Arc<ManualClock>) -> GenericI2cDevice {
    let flow = format!(
        r"
schema_version: 1
flow: {{ id: f, name: F, kind: device_behavior }}
nodes:
  - {{ id: cold, kind: device_behavior.initial_state, data: {{ state_name: cold }} }}
  - {{ id: warm, kind: device_behavior.state, data: {{ state_name: warm }} }}
  - {{ id: tick, kind: device_behavior.interval, data: {{ duration: {interval_us}, unit: us }} }}
edges:
  - {{ id: a, kind: device_behavior.signal, source: cold, target: tick, targetHandle: in }}
  - {{ id: b, kind: device_behavior.transition, source: cold, target: warm, data: {{ trigger: heat, delay_value: 100, delay_unit: ms }} }}
"
    );
    let mut model = DeviceModel::from_yaml(&format!(
        "schema_version: 1\ndevice: {{ id: {id}, name: S, bus: i2c, model: generic-i2c-register, i2c: {{}}, commands: [], registers: [] }}"
    ))
    .unwrap();
    model.apply_behavior_flow(&flow, ".").unwrap();
    model.into_i2c_device_with_clock(clock.clone()).unwrap()
}

#[test]
fn a_fast_interval_does_not_delay_work_that_is_on_time() {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    for (id, interval_us) in [("fast", 1), ("other", 2)] {
        registry
            .register(Arc::new(ticking(id, interval_us, &clock)))
            .unwrap();
    }
    registry
        .register(Arc::new(sensor("slow", 100_000, 1_000_000, &clock)))
        .unwrap();
    registry
        .register(Arc::new(
            DeviceModel::from_yaml("schema_version: 1\ndevice: { id: bank, name: B, bus: gpio, model: generic-gpio-bank, commands: [], gpio: { lines: [{ offset: 0, name: A, direction: output }] } }")
                .unwrap()
                .into_gpio_device()
                .unwrap(),
        ))
        .unwrap();
    let topology = Topology::from_yaml(
        "schema_version: 1\nconnections:\n  - { from: slow.warm, to: bank.A, delay_ns: 50000000 }\n",
    )
    .unwrap();
    registry.attach_topology(&topology, clock.clone()).unwrap();
    let delivered = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&delivered);
    registry.set_signal_observer(Arc::new(move |step| {
        if step.phase == SignalPhase::Delivered {
            sink.lock().unwrap().push(step.time_ns);
        }
    }));
    // The live pump runs about every millisecond.
    let mut changes = Vec::new();
    for _ in 0..200 {
        clock.advance(Duration::from_millis(1)).unwrap();
        for (id, event) in registry.run_due_events().unwrap() {
            changes.push((id, time(&event)));
        }
    }
    let expected = ["fast", "other", "slow"].map(|id| (id.to_owned(), 100 * MS));
    assert_eq!(changes, expected);
    assert_eq!(*delivered.lock().unwrap(), [50 * MS, 150 * MS]);
}

#[test]
fn a_transfer_shortly_before_the_pump_does_not_stop_a_device_after_a_pause() {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    for id in ["a", "b"] {
        registry
            .register(Arc::new(sensor(id, 1_000, 1_000, &clock)))
            .unwrap();
    }
    clock.advance(Duration::from_secs(3_600)).unwrap();
    registry
        .transfer_i2c(
            "a",
            &[I2cMessage {
                read: true,
                data: Vec::new(),
                read_length: 1,
            }],
        )
        .unwrap();
    clock.advance(Duration::from_millis(1)).unwrap();
    registry.run_due_events().unwrap();
    clock.advance(Duration::from_millis(5)).unwrap();
    assert_eq!(registry.run_due_events().unwrap().len(), 5 + 5);
}

#[test]
fn a_failing_device_does_not_hide_the_events_of_others() {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    // The third event of `bad` has no transition in the state that gets it.
    let bad = model("bad", 1_000, 1_000).replace("[{ event: cool, target: cold }]", "[]");
    registry.register(Arc::new(build(&bad, &clock))).unwrap();
    for id in ["a", "z"] {
        registry
            .register(Arc::new(sensor(id, 1_000, 1_000, &clock)))
            .unwrap();
    }
    clock.advance(Duration::from_millis(3)).unwrap();
    assert!(registry.run_due_events().is_err());
    let count = |events: &[(String, DeviceEvent)], id: &str| {
        events.iter().filter(|(device, _)| device == id).count()
    };
    let events = registry.run_due_events().unwrap();
    let counts = ["a", "bad", "z"].map(|id| count(&events, id));
    assert_eq!(counts, [3, 1, 3]);
}
