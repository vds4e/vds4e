//! The end of a `wait_for_event` step.

use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use vds_core::{
    device::{DeviceError, DeviceTransfer, I2cMessage, I2cTransfer},
    event::DeviceEvent,
};
use vds_scenario::{
    ObservedEvent, ResultStatus, ScenarioDocument, ScenarioExecutor, ScenarioResult,
    ScenarioRuntime, StepFailureKind,
};

const MS: u64 = 1_000_000;

/// Has one event, which only `deadline_ns` can announce.
struct OneEvent {
    now_ns: Cell<u64>,
    event_ns: Cell<Option<u64>>,
    deadline_ns: Option<u64>,
    /// Set when time reaches the end of the wait.
    cancel: Option<Arc<AtomicBool>>,
}

impl ScenarioRuntime for OneEvent {
    fn now_ns(&self) -> u64 {
        self.now_ns.get()
    }
    fn advance_time(&self, duration_ns: u64) -> Result<Vec<ObservedEvent>, String> {
        self.now_ns.set(self.now_ns.get() + duration_ns);
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        let due = self
            .event_ns
            .get()
            .filter(|time| *time <= self.now_ns.get());
        if due.is_some() {
            self.event_ns.set(None);
        }
        Ok(due
            .into_iter()
            .map(|virtual_time_ns| ObservedEvent {
                device_id: "device".to_owned(),
                event: DeviceEvent::StateTransition {
                    from_state: "a".to_owned(),
                    to_state: "b".to_owned(),
                    trigger: "go".to_owned(),
                    virtual_time_ns,
                    result: "success",
                },
            })
            .collect())
    }
    fn next_event_deadline_ns(&self) -> Result<Option<u64>, String> {
        Ok(self.deadline_ns.filter(|time| *time > self.now_ns.get()))
    }
    fn reset_device(&self, _: &str) -> Result<Vec<ObservedEvent>, String> {
        unreachable!()
    }
    fn send_spi(&self, _: &str, _: &[u8]) -> Result<DeviceTransfer, DeviceError> {
        unreachable!()
    }
    fn send_i2c(&self, _: &str, _: &[I2cMessage]) -> Result<I2cTransfer, DeviceError> {
        unreachable!()
    }
    fn set_fault_enabled(&self, _: &str, _: bool) -> Result<(), String> {
        unreachable!()
    }
    fn read_register(&self, _: &str, _: &str) -> Result<u64, String> {
        unreachable!()
    }
    fn current_state(&self, _: &str) -> Result<Option<String>, String> {
        unreachable!()
    }
    fn run_due_events(&self) -> Result<Vec<ObservedEvent>, String> {
        self.advance_time(0)
    }
}

/// Waits 7 ms for an event at `event_ns`.
fn wait(event_ns: u64, deadline_ns: Option<u64>, cancelled: bool) -> ScenarioResult {
    let cancel = Arc::new(AtomicBool::new(false));
    let runtime = OneEvent {
        now_ns: Cell::new(0),
        event_ns: Cell::new(Some(event_ns)),
        deadline_ns,
        cancel: cancelled.then(|| Arc::clone(&cancel)),
    };
    let yaml = "schema_version: 1\nscenario: { id: w, name: W, timeout_ms: 20 }\nsteps:\n  - { id: wait, action: wait_for_event, event: state_transition, timeout_ms: 7 }\n";
    ScenarioExecutor::new(runtime)
        .with_cancellation(cancel)
        .run(&ScenarioDocument::from_yaml(yaml).unwrap())
}

#[test]
fn an_event_of_the_last_advance_ends_the_wait() {
    // No deadline is left, or only one after the timeout.
    for deadline in [None, Some(9 * MS)] {
        for event in [5 * MS, 7 * MS] {
            let result = wait(event, deadline, false);
            assert_eq!(result.status, ResultStatus::Passed, "{result:#?}");
            assert_eq!(result.duration_virtual_ns, 7 * MS);
        }
    }
}

#[test]
fn an_event_exactly_at_the_timeout_counts_and_a_later_one_does_not() {
    let at = wait(7 * MS, Some(7 * MS), false);
    assert_eq!(at.status, ResultStatus::Passed, "{at:#?}");
    assert_eq!(at.duration_virtual_ns, 7 * MS);
    for deadline in [None, Some(7 * MS + 1)] {
        let after = wait(7 * MS + 1, deadline, false);
        assert_eq!(after.status, ResultStatus::Failed, "{after:#?}");
        assert_eq!(after.steps[0].failure_kind, Some(StepFailureKind::Timeout));
        assert_eq!(after.duration_virtual_ns, 7 * MS);
    }
}

#[test]
fn a_run_cancelled_in_the_last_advance_is_skipped() {
    for event in [5 * MS, 9 * MS] {
        for deadline in [None, Some(9 * MS)] {
            let result = wait(event, deadline, true);
            assert_eq!(result.status, ResultStatus::Skipped, "{result:#?}");
        }
    }
}
