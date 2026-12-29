//! `advance_time` gives the same run for one long step and many short ones.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use vds_core::{
    clock::ManualClock,
    device::{DeviceError, DeviceTransfer, I2cMessage, I2cTransfer},
    registry::DeviceRegistry,
};
use vds_device_model::DeviceModel;
use vds_events::EventBus;
use vds_scenario::{
    ObservedEvent, RegistryRuntime, ResultStatus, ScenarioDocument, ScenarioExecutor,
    ScenarioRuntime,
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
    - { name: TEMP, address: 0x10, width_bits: 8, reset_value: 0, access: ro }
  state_machine:
    initial_state: cold
    states:
      cold:
        entry_actions: [{ set_register: { name: TEMP, value: 25 } }]
        transitions: [{ event: heat, target: warm }]
        delayed_events: [{ event: heat, delay_us: 1000 }]
      warm:
        entry_actions: [{ set_register: { name: TEMP, value: 26 } }]
        transitions: [{ event: cool, target: cold }]
        delayed_events: [{ event: cool, delay_us: 1000 }]
";

#[test]
fn a_cancelled_run_leaves_a_long_step() {
    /// Sets the cancel flag at the tenth deadline of the step.
    struct Cancelling {
        inner: RegistryRuntime,
        steps: AtomicUsize,
        cancel: Arc<AtomicBool>,
    }
    impl ScenarioRuntime for Cancelling {
        fn advance_time(&self, duration_ns: u64) -> Result<Vec<ObservedEvent>, String> {
            if self.steps.fetch_add(1, Ordering::Relaxed) == 9 {
                self.cancel.store(true, Ordering::Relaxed);
            }
            self.inner.advance_time(duration_ns)
        }
        fn now_ns(&self) -> u64 {
            self.inner.now_ns()
        }
        fn reset_device(&self, device: &str) -> Result<Vec<ObservedEvent>, String> {
            self.inner.reset_device(device)
        }
        fn send_spi(&self, device: &str, tx: &[u8]) -> Result<DeviceTransfer, DeviceError> {
            self.inner.send_spi(device, tx)
        }
        fn send_i2c(
            &self,
            device: &str,
            messages: &[I2cMessage],
        ) -> Result<I2cTransfer, DeviceError> {
            self.inner.send_i2c(device, messages)
        }
        fn set_fault_enabled(&self, fault: &str, enabled: bool) -> Result<(), String> {
            self.inner.set_fault_enabled(fault, enabled)
        }
        fn read_register(&self, device: &str, register: &str) -> Result<u64, String> {
            self.inner.read_register(device, register)
        }
        fn current_state(&self, device: &str) -> Result<Option<String>, String> {
            self.inner.current_state(device)
        }
        fn next_event_deadline_ns(&self) -> Result<Option<u64>, String> {
            self.inner.next_event_deadline_ns()
        }
        fn run_due_events(&self) -> Result<Vec<ObservedEvent>, String> {
            self.inner.run_due_events()
        }
    }

    for step in [
        "action: advance_time, duration_ms: 900",
        "action: wait_for_event, event: fault_triggered, timeout_ms: 900",
    ] {
        let cancel = Arc::new(AtomicBool::new(false));
        let runtime = Cancelling {
            inner: runtime(),
            steps: AtomicUsize::new(0),
            cancel: Arc::clone(&cancel),
        };
        let yaml = format!(
            "schema_version: 1\nscenario: {{ id: c, name: C, timeout_ms: 1000 }}\nsteps:\n  - {{ id: long, {step} }}\n"
        );
        let result = ScenarioExecutor::new(runtime)
            .with_cancellation(cancel)
            .run(&ScenarioDocument::from_yaml(&yaml).unwrap());
        assert_eq!(result.status, ResultStatus::Skipped, "{result:#?}");
        assert_eq!(result.duration_virtual_ns, 10_000_000);
    }
}

fn runtime() -> RegistryRuntime {
    let clock = Arc::new(ManualClock::default());
    let registry = DeviceRegistry::new();
    registry
        .register(Arc::new(
            DeviceModel::from_yaml(MODEL)
                .unwrap()
                .into_i2c_device_with_clock(clock.clone())
                .unwrap(),
        ))
        .unwrap();
    RegistryRuntime::new(Arc::new(registry), clock)
}

/// Runs `steps` and returns `(time, state change)` of every published change.
fn run(steps: &str) -> Vec<(u64, String)> {
    let bus = Arc::new(EventBus::new(10_000, 10_000));
    let yaml = format!(
        "schema_version: 1\nscenario: {{ id: steps, name: Steps, timeout_ms: 1000 }}\nsteps:\n{steps}  - {{ id: end, action: assert_register, device: sensor, register: TEMP, expected: 26 }}\n"
    );
    let result = ScenarioExecutor::new(runtime())
        .with_event_bus(Arc::clone(&bus), "run".to_owned())
        .run(&ScenarioDocument::from_yaml(&yaml).unwrap());
    assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
    bus.events_after(0)
        .into_iter()
        .filter(|event| event.event_type.as_str() == "state_transition")
        .map(|event| (event.timestamp_virtual_ns, format!("{:?}", event.payload)))
        .collect()
}

#[test]
fn a_long_step_runs_a_repeating_event_every_time() {
    use std::fmt::Write as _;

    let short = (0..501).fold(String::new(), |mut yaml, index| {
        writeln!(
            yaml,
            "  - {{ id: step{index}, action: advance_time, duration_ms: 1 }}"
        )
        .unwrap();
        yaml
    });
    let short = run(&short);
    assert_eq!(short.len(), 501);
    assert_eq!(short[1].0, 2_000_000);
    let long = run("  - { id: long, action: advance_time, duration_ms: 501 }\n");
    assert_eq!(long, short);
}
