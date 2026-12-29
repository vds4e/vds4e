//! Device events of a step that fails, also when no other step follows.

use std::sync::Arc;

use vds_core::{clock::ManualClock, registry::DeviceRegistry};
use vds_device_model::DeviceModel;
use vds_events::{EventBus, EventPayload};
use vds_scenario::{
    CoverageTargets, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
    ScenarioResult,
};

/// `start` leaves `idle` after 1 ms, or when the application writes `CTRL`.
fn sensor(id: &str, transitions: &str) -> String {
    format!(
        r"
schema_version: 1
device:
  id: {id}
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: {{ register_address_bytes: 1, auto_increment: true }}
  commands: []
  registers:
    - {{ name: CTRL, address: 0, width_bits: 8, reset_value: 0, access: rw, write_event: start }}
    - {{ name: ID, address: 1, width_bits: 8, reset_value: 0, access: ro }}
  state_machine:
    initial_state: idle
    states:
      idle:
        transitions: {transitions}
        delayed_events: [{{ event: start, delay_us: 1000 }}]
      busy: {{}}
"
    )
}

/// Runs the steps with a working and a broken sensor and returns the result with
/// `(type, virtual time)` of every published event.
fn run(steps: &str) -> (ScenarioResult, Vec<(String, u64)>) {
    let models = [
        sensor("good", "[{ event: start, target: busy }]"),
        sensor("bad", "[]"),
    ]
    .map(|yaml| DeviceModel::from_yaml(&yaml).unwrap());
    let targets = CoverageTargets::from_models(&models);
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    for model in models {
        registry
            .register(Arc::new(
                model.into_i2c_device_with_clock(clock.clone()).unwrap(),
            ))
            .unwrap();
    }
    let bus = Arc::new(EventBus::new(100, 100));
    let yaml = format!(
        "schema_version: 1\nscenario: {{ id: s, name: S, timeout_ms: 20 }}\nsteps:\n{steps}"
    );
    let result = ScenarioExecutor::new(RegistryRuntime::new(Arc::new(registry), clock))
        .with_event_bus(Arc::clone(&bus), "run".to_owned())
        .with_coverage(Arc::new(targets))
        .run(&ScenarioDocument::from_yaml(&yaml).unwrap());
    let events = bus
        .events_after(0)
        .into_iter()
        .map(|event| {
            let kind = match &event.payload {
                EventPayload::ScenarioStepCompleted { step_id, .. } => format!("end {step_id}"),
                _ => event.event_type.as_str().to_owned(),
            };
            (kind, event.timestamp_virtual_ns)
        })
        .collect();
    (result, events)
}

/// Checks that the state change of `good` was reported once, within `step`.
fn assert_reported(result: &ScenarioResult, events: &[(String, u64)], step: &str, time_ns: u64) {
    let changes = events
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| kind == "state_transition")
        .collect::<Vec<_>>();
    let [(position, (_, time))] = changes.as_slice() else {
        panic!("one state change expected: {events:?}");
    };
    assert_eq!(*time, time_ns);
    assert_eq!(events[position + 1].0, format!("end {step}"));
    let coverage = result.coverage.as_ref().unwrap();
    let good = coverage
        .devices
        .iter()
        .find(|device| device.device_id == "good")
        .unwrap();
    assert_eq!(good.transitions.covered, 1);
}

#[test]
fn a_failing_last_step_reports_the_events_of_other_devices() {
    for step in [
        "action: advance_time, duration_ms: 5",
        "action: wait_for_event, event: fault_triggered, timeout_ms: 5",
    ] {
        // Coverage reports only the devices that a step names.
        let (result, events) = run(&format!(
            "  - {{ id: named, action: assert_state, device: good, expected: idle }}\n  - {{ id: last, {step} }}\n"
        ));
        assert_eq!(result.status, ResultStatus::Failed, "{result:#?}");
        assert_reported(&result, &events, "last", 1_000_000);
    }
}

const FAILED_BURST: &str = "  - { id: burst, action: send_i2c, device: good, messages: [{ write: '00 01 02' }], save_as: burst }\n";

#[test]
fn a_rejected_last_transfer_reports_what_it_changed() {
    let (result, events) = run(FAILED_BURST);
    // A rejected transfer is a result that later steps can check.
    assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
    assert_reported(&result, &events, "burst", 0);
}

#[test]
fn a_failing_last_spi_command_reports_what_it_started() {
    // The write has started when the state machine refuses `configure`.
    let model = DeviceModel::from_yaml(
        r"
schema_version: 1
device:
  id: flash
  name: Flash
  bus: spi
  model: generic-spi-command
  memory: { size_bytes: 1024, page_size_bytes: 256, sector_size_bytes: 512, erased_value: 0xFF }
  busy: { register_address: 0, mask: 1 }
  commands:
    - { name: WRITE_CONTROL, opcode: 0x01, operation: register_write, register: CONTROL, event: configure, timing: { latency_us: 50, busy_during_operation: true } }
  registers:
    - { name: STATUS, address: 0, width_bits: 8, reset_value: 0, access: ro }
    - { name: CONTROL, address: 1, width_bits: 8, reset_value: 0, access: rw }
  state_machine:
    initial_state: idle
    states:
      idle: { transitions: [{ event: write_started, target: writing }] }
      writing: {}
",
    )
    .unwrap();
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    registry
        .register(Arc::new(
            model.into_spi_device_with_clock(clock.clone()).unwrap(),
        ))
        .unwrap();
    let bus = Arc::new(EventBus::new(100, 100));
    let document = ScenarioDocument::from_yaml(
        "schema_version: 1\nscenario: { id: s, name: S, timeout_ms: 20 }\nsteps:\n  - { id: write, action: send_spi, device: flash, tx: '01 55', save_as: write }\n",
    )
    .unwrap();
    let _ = ScenarioExecutor::new(RegistryRuntime::new(Arc::new(registry), clock))
        .with_event_bus(Arc::clone(&bus), "run".to_owned())
        .run(&document);
    let kinds = bus
        .events_after(0)
        .iter()
        .map(|event| event.event_type.as_str().to_owned())
        .collect::<Vec<_>>();
    let end = kinds
        .iter()
        .position(|kind| kind == "scenario_step_completed")
        .unwrap();
    assert!(
        kinds[..end].ends_with(&[
            "state_transition".to_owned(),
            "operation_started".to_owned()
        ]),
        "{kinds:?}"
    );
}

#[test]
fn a_wait_finds_an_event_of_a_rejected_transfer() {
    let (result, events) = run(&format!(
        "{FAILED_BURST}  - {{ id: wait, action: wait_for_event, device: good, event: state_transition, timeout_ms: 0 }}\n"
    ));
    assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
    assert_reported(&result, &events, "burst", 0);
}
