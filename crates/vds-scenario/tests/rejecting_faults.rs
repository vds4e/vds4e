//! The `fault_triggered` event of a fault that rejects a transfer.

use std::sync::Arc;

use vds_core::{clock::ManualClock, device::Device, registry::DeviceRegistry};
use vds_device_model::DeviceModel;
use vds_events::{DomainEvent, EventBus, EventPayload};
use vds_scenario::{
    CoverageTargets, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
    ScenarioResult,
};

const SPI: &str = r"
schema_version: 1
device:
  id: flash
  name: Flash
  bus: spi
  model: generic-spi-command
  commands:
    - { name: READ_ID, opcode: 0x9F, response: [0xEF] }
  registers: []
";

const I2C: &str = r"
schema_version: 1
device:
  id: sensor
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: { register_address_bytes: 1, auto_increment: true }
  commands: []
  registers:
    - { name: ID, address: 0, width_bits: 8, reset_value: 0x60, access: ro }
";

/// `noise` changes the response and lets the transfer go on; `reject` ends it.
const FAULTS: &str = r"
  faults:
    - { id: noise, enabled: false, priority: 1, target: { command: COMMAND }, trigger: always, action: { type: corrupt_response, xor_mask: 1 } }
    - { id: reject, target: { command: COMMAND }, trigger: { first_n: 1 }, action: ACTION }
";

const SEND_SPI: &str = "action: send_spi, device: flash, tx: '9F'";
const SEND_I2C: &str = "action: send_i2c, device: sensor, messages: [{ write: '00' }, { read: 1 }]";

const ACTIONS: [(&str, &str); 3] = [
    (
        "return_error",
        "{ type: return_error, code: e, message: m }",
    ),
    ("timeout", "{ type: timeout, duration_ms: 5 }"),
    ("drop", "{ type: drop }"),
];

fn run(device: &str, action: &str, steps: &str) -> (ScenarioResult, Vec<Arc<DomainEvent>>) {
    let (yaml, command) = if device == "flash" {
        (SPI, "READ_ID")
    } else {
        (I2C, "i2c_read")
    };
    let faults = FAULTS.replace("COMMAND", command).replace("ACTION", action);
    let model = DeviceModel::from_yaml(&format!("{yaml}{faults}")).unwrap();
    let targets = CoverageTargets::from_models([&model]);
    let clock = Arc::new(ManualClock::default());
    let device: Arc<dyn Device> = if device == "flash" {
        Arc::new(model.into_spi_device_with_clock(clock.clone()).unwrap())
    } else {
        Arc::new(model.into_i2c_device_with_clock(clock.clone()).unwrap())
    };
    let registry = DeviceRegistry::new();
    registry.register(device).unwrap();
    let bus = Arc::new(EventBus::new(100, 100));
    let document = ScenarioDocument::from_yaml(&format!(
        "schema_version: 1\nscenario: {{ id: s, name: S, timeout_ms: 20 }}\nsteps:\n{steps}"
    ))
    .unwrap();
    let result = ScenarioExecutor::new(RegistryRuntime::new(Arc::new(registry), clock))
        .with_event_bus(Arc::clone(&bus), "run-7".to_owned())
        .with_coverage(Arc::new(targets))
        .run(&document);
    (result, bus.events_after(0))
}

fn step_end(events: &[Arc<DomainEvent>], step: &str) -> usize {
    events
        .iter()
        .position(|event| {
            matches!(&event.payload, EventPayload::ScenarioStepCompleted { step_id, .. } if step_id == step)
        })
        .unwrap()
}

/// Position and ID of every reported fault.
fn faults(events: &[Arc<DomainEvent>]) -> Vec<(usize, &str)> {
    events
        .iter()
        .enumerate()
        .filter_map(|(position, event)| match &event.payload {
            EventPayload::FaultTriggered { fault_id, .. } => Some((position, fault_id.as_str())),
            _ => None,
        })
        .collect()
}

fn assert_one_event(device: &str, send: &str) {
    for (name, action) in ACTIONS {
        // The second transfer passes, so it must not repeat the event.
        let (result, events) = run(
            device,
            action,
            &format!(
                "  - {{ id: later, action: advance_time, duration_ms: 2 }}
  - {{ id: send, {send}, save_as: first }}
  - {{ id: wait, action: wait_for_event, device: {device}, event: fault_triggered, timeout_ms: 0 }}
  - {{ id: again, {send}, save_as: second }}
  - {{ id: no_more, action: wait_for_event, event: fault_triggered, timeout_ms: 1 }}
"
            ),
        );
        let statuses = result
            .steps
            .iter()
            .map(|step| step.status)
            .collect::<Vec<_>>();
        let mut expected = [ResultStatus::Passed; 5];
        expected[4] = ResultStatus::Failed;
        assert_eq!(statuses, expected, "{name}: {result:#?}");

        let reported = faults(&events);
        let [(position, "reject")] = reported.as_slice() else {
            panic!("{name}: one event expected: {events:#?}");
        };
        assert!(step_end(&events, "later") < *position);
        assert!(*position < step_end(&events, "send"));
        let event = &events[*position];
        assert_eq!(event.device_id.as_deref(), Some(device));
        assert_eq!(event.scenario_run_id.as_deref(), Some("run-7"));
        assert_eq!(event.timestamp_virtual_ns, 2_000_000);
        assert!(
            matches!(&event.payload, EventPayload::FaultTriggered { action, trigger_count: 1, .. } if action == name),
            "{event:?}"
        );

        let coverage = result.coverage.unwrap();
        let [covered] = coverage.devices.as_slice() else {
            panic!("one device expected: {coverage:?}");
        };
        assert_eq!((covered.faults.covered, covered.faults.total), (1, 2));
    }
}

#[test]
fn a_rejected_spi_transfer_reports_its_fault_once() {
    assert_one_event("flash", SEND_SPI);
}

#[test]
fn a_rejected_i2c_transfer_reports_its_fault_once() {
    assert_one_event("sensor", SEND_I2C);
}

#[test]
fn an_earlier_fault_of_the_transfer_is_reported_first() {
    for (device, send) in [("flash", SEND_SPI), ("sensor", SEND_I2C)] {
        let (result, events) = run(
            device,
            "{ type: drop }",
            &format!(
                "  - {{ id: on, action: enable_fault, fault: noise }}\n  - {{ id: send, {send}, save_as: sent }}\n"
            ),
        );
        assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
        let ids = faults(&events)
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["noise", "reject"], "{device}");
    }
}
