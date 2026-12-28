//! `send_i2c` scenario action and I2C register-device faults.

use std::sync::Arc;

use vds_core::{clock::ManualClock, registry::DeviceRegistry};
use vds_device_model::DeviceModel;
use vds_scenario::{
    CoverageTargets, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
    ScenarioResult,
};

const MODEL: &str = r"
schema_version: 1
device:
  id: sensor
  name: Sensor
  bus: i2c
  model: generic-i2c-register
  i2c: { register_address_bytes: 1, auto_increment: true }
  commands: []
  registers:
    - { name: CHIP_ID, address: 0x00, width_bits: 8, reset_value: 0x60, access: ro, description: '' }
    - { name: CONTROL, address: 0x01, width_bits: 8, reset_value: 0x00, access: rw, description: '' }
    - { name: DATA, address: 0x02, width_bits: 8, reset_value: 0x0F, access: ro, description: '' }
  faults:
    - { id: nack, enabled: false, trigger: { first_n: 1 }, target: { command: i2c_read }, action: { type: return_error, code: nack, message: no ack } }
    - { id: wrong-id, enabled: false, trigger: always, target: { register: CHIP_ID }, action: { type: stuck_at, value: 0x58 } }
    - { id: noisy, enabled: false, trigger: always, target: { command: i2c_read, register: DATA }, action: { type: corrupt_response, xor_mask: 0xFF } }
    - { id: control-stuck, enabled: false, trigger: always, target: { command: i2c_write, register: CONTROL }, action: { type: stuck_at, value: 0x01, mask: 0x01 } }
";

fn run(steps: &str) -> ScenarioResult {
    let clock = Arc::new(ManualClock::default());
    let model = DeviceModel::from_yaml(MODEL).unwrap();
    let targets = Arc::new(CoverageTargets::from_models([&model]));
    let registry = DeviceRegistry::new();
    registry
        .register(Arc::new(
            model.into_i2c_device_with_clock(clock.clone()).unwrap(),
        ))
        .unwrap();
    let yaml = format!(
        "schema_version: 1\nscenario: {{ id: i2c, name: I2C, timeout_ms: 10 }}\nsteps:\n{steps}"
    );
    ScenarioExecutor::new(RegistryRuntime::new(Arc::new(registry), clock))
        .with_coverage(targets)
        .run(&ScenarioDocument::from_yaml(&yaml).unwrap())
}

fn assert_passed(result: &ScenarioResult) {
    assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
}

#[test]
fn combined_transfer_concatenates_reads_and_covers_registers() {
    let result = run(r#"
  - { id: write, action: send_i2c, device: sensor, messages: [{ write: "01 A5" }], save_as: written }
  - { id: nothing_read, action: assert_register, device: sensor, register: CONTROL, expected: 165 }
  - { id: read, action: send_i2c, device: sensor, messages: [{ write: "00" }, { read: 1 }, { read: 2 }], save_as: all }
  - { id: check, action: assert_response, source: all, expected: "60 A5 0F" }
"#);
    assert_passed(&result);
    let registers = &result.coverage.unwrap().devices[0].registers;
    assert_eq!((registers.covered, registers.total), (3, 3));
}

#[test]
fn transient_error_fails_one_transfer_and_counts_as_covered() {
    let result = run(r#"
  - { id: on, action: enable_fault, fault: nack }
  - { id: first, action: send_i2c, device: sensor, messages: [{ write: "00" }, { read: 1 }], save_as: first }
  - { id: failed, action: assert_error, source: first, expected_code: fault_return_error }
  - { id: retry, action: send_i2c, device: sensor, messages: [{ write: "00" }, { read: 1 }], save_as: second }
  - { id: recovered, action: assert_response, source: second, expected: "60" }
"#);
    assert_passed(&result);
    let faults = &result.coverage.unwrap().devices[0].faults;
    assert!(!faults.missed.contains(&"nack".to_owned()), "{faults:?}");
}

#[test]
fn stuck_register_holds_until_reset_and_corruption_leaves_state_intact() {
    let result = run(r#"
  - { id: on, action: enable_fault, fault: wrong-id }
  - { id: noisy, action: enable_fault, fault: noisy }
  - { id: read, action: send_i2c, device: sensor, messages: [{ write: "00" }, { read: 3 }], save_as: all }
  - { id: wrong, action: assert_response, source: all, expected: "58 00 F0" }
  - { id: data_intact, action: assert_register, device: sensor, register: DATA, expected: 15 }
  - { id: event, action: wait_for_event, device: sensor, event: fault_triggered, timeout_ms: 1 }
  - { id: off, action: disable_fault, fault: wrong-id }
  - { id: noisy_off, action: disable_fault, fault: noisy }
  - { id: still, action: assert_register, device: sensor, register: CHIP_ID, expected: 88 }
  - { id: reset, action: reset_device, device: sensor }
  - { id: read_again, action: send_i2c, device: sensor, messages: [{ write: "00" }, { read: 3 }], save_as: clean }
  - { id: right, action: assert_response, source: clean, expected: "60 00 0F" }
"#);
    assert_passed(&result);
}

#[test]
fn masked_stuck_bit_survives_writes() {
    let result = run(r#"
  - { id: on, action: enable_fault, fault: control-stuck }
  - { id: write, action: send_i2c, device: sensor, messages: [{ write: "01 F0" }], save_as: written }
  - { id: held, action: assert_register, device: sensor, register: CONTROL, expected: 241 }
"#);
    assert_passed(&result);
}

#[test]
fn schema_rejects_malformed_messages() {
    for messages in [
        "[]",
        "[{}]",
        "[{ read: 0 }]",
        "[{ write: \"0\" }]",
        "[{ read: 1, write: \"00\" }]",
    ] {
        let yaml = format!(
            "schema_version: 1\nscenario: {{ id: a, name: a, timeout_ms: 1 }}\nsteps:\n  - {{ id: s, action: send_i2c, device: d, messages: {messages}, save_as: r }}"
        );
        assert!(ScenarioDocument::from_yaml(&yaml).is_err(), "{messages}");
    }
}

#[test]
fn model_validation_rejects_faults_the_runtime_cannot_apply() {
    for (target, action) in [
        ("{ command: READ_ID }", "{ type: drop }"),
        ("{ state: ready }", "{ type: drop }"),
        ("{ command: i2c_read }", "{ type: delay, duration_ms: 1 }"),
        ("{}", "{ type: corrupt_response, xor_mask: 1 }"),
    ] {
        let (head, _) = MODEL.split_once("  faults:").unwrap();
        let yaml = format!(
            "{head}  faults:\n    - {{ id: bad, trigger: always, target: {target}, action: {action} }}\n"
        );
        let error = DeviceModel::from_yaml(&yaml).unwrap_err().to_string();
        assert!(error.contains("bad"), "{target} {action}: {error}");
    }
}
