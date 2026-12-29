//! Deterministic execution of scenario steps against a runtime.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tracing::{info, warn};
use vds_core::{
    device::{DeviceError, I2cMessage},
    event::DeviceEvent,
};
use vds_events::{EventBus, EventDraft, EventPayload};

use crate::{
    CommandResult, CoverageTargets, I2cStepMessage, ObservedEvent, ResultStatus, ScenarioAction,
    ScenarioDocument, ScenarioResult, ScenarioRuntime, StepFailureKind, StepResult,
    coverage::CoverageRecorder,
};

pub struct ScenarioExecutor<R> {
    runtime: R,
    results: HashMap<String, CommandResult>,
    events: Vec<ObservedEvent>,
    event_cursor: usize,
    event_bus: Option<Arc<EventBus>>,
    scenario_run_id: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    coverage_targets: Option<Arc<CoverageTargets>>,
    coverage: CoverageRecorder,
}

impl<R: ScenarioRuntime> ScenarioExecutor<R> {
    #[must_use]
    pub fn new(runtime: R) -> Self {
        Self {
            runtime,
            results: HashMap::new(),
            events: Vec::new(),
            event_cursor: 0,
            event_bus: None,
            scenario_run_id: None,
            cancel: None,
            coverage_targets: None,
            coverage: CoverageRecorder::default(),
        }
    }

    /// Reports which declared device behavior each run exercised (ADR 0013).
    #[must_use]
    pub fn with_coverage(mut self, targets: Arc<CoverageTargets>) -> Self {
        self.coverage_targets = Some(targets);
        self
    }

    /// Stops the run once the flag is set: before the next step, or between two
    /// deadlines of a step that advances time.
    #[must_use]
    pub fn with_cancellation(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    #[must_use]
    pub fn with_event_bus(mut self, event_bus: Arc<EventBus>, scenario_run_id: String) -> Self {
        self.event_bus = Some(event_bus);
        self.scenario_run_id = Some(scenario_run_id);
        self
    }

    pub fn run(&mut self, document: &ScenarioDocument) -> ScenarioResult {
        self.results.clear();
        self.events.clear();
        self.event_cursor = 0;
        self.coverage = CoverageRecorder::default();
        if let Some(targets) = &self.coverage_targets {
            for device in targets.scope(document) {
                if let Ok(Some(state)) = self.runtime.current_state(&device) {
                    self.coverage.state(&device, &state);
                }
            }
        }
        let started = self.runtime.now_ns();
        let deadline =
            started.saturating_add(document.scenario.timeout_ms.saturating_mul(1_000_000));
        info!(component = "scenario", event = "scenario_started", scenario_id = %document.scenario.id, virtual_time_ns = started, "scenario started");
        self.publish(
            None,
            EventPayload::ScenarioStarted {
                scenario_id: document.scenario.id.clone(),
            },
        );
        let mut steps = Vec::with_capacity(document.steps.len());
        let mut stopped = false;
        for step in &document.steps {
            if self.is_cancelled() {
                stopped = true;
            }
            if stopped {
                let now = self.runtime.now_ns();
                steps.push(StepResult {
                    step_id: step.id.clone(),
                    action: step.action.name().to_owned(),
                    status: ResultStatus::Skipped,
                    started_virtual_ns: now,
                    completed_virtual_ns: now,
                    error: None,
                    failure_kind: None,
                });
                continue;
            }
            let step_started = self.runtime.now_ns();
            self.publish(
                None,
                EventPayload::ScenarioStepStarted {
                    step_id: step.id.clone(),
                    action: step.action.name().to_owned(),
                },
            );
            let outcome = if step_started > deadline {
                Err(SCENARIO_TIMEOUT_EXCEEDED.to_owned())
            } else {
                self.execute(&step.action, deadline)
            };
            // An operation that failed returned no events, but some may have run.
            let unreported = self.runtime.take_unreported_events();
            self.record_events(unreported);
            let completed = self.runtime.now_ns();
            let (status, error, failure_kind) = match outcome {
                Ok(()) => (ResultStatus::Passed, None, None),
                Err(error) if error == SCENARIO_CANCELLED => {
                    stopped = true;
                    (ResultStatus::Skipped, None, None)
                }
                Err(error) => {
                    if !step.continue_on_failure {
                        stopped = true;
                    }
                    let kind = classify_failure(&step.action, &error);
                    (ResultStatus::Failed, Some(error), Some(kind))
                }
            };
            log_step(
                &document.scenario.id,
                &step.id,
                step.action.name(),
                status,
                step_started,
                completed,
                error.as_deref(),
            );
            self.publish(
                None,
                EventPayload::ScenarioStepCompleted {
                    step_id: step.id.clone(),
                    action: step.action.name().to_owned(),
                    status: status_name(status).to_owned(),
                    error: error.clone(),
                },
            );
            steps.push(StepResult {
                step_id: step.id.clone(),
                action: step.action.name().to_owned(),
                status,
                started_virtual_ns: step_started,
                completed_virtual_ns: completed,
                error,
                failure_kind,
            });
        }
        self.finish_result(document, started, steps)
    }

    fn finish_result(
        &self,
        document: &ScenarioDocument,
        started: u64,
        steps: Vec<StepResult>,
    ) -> ScenarioResult {
        let completed = self.runtime.now_ns();
        let passed = steps
            .iter()
            .filter(|step| step.status == ResultStatus::Passed)
            .count();
        let failed = steps
            .iter()
            .filter(|step| step.status == ResultStatus::Failed)
            .count();
        let skipped = steps
            .iter()
            .filter(|step| step.status == ResultStatus::Skipped)
            .count();
        // Steps are skipped after a failure or a cancellation; a cancelled run did not pass.
        let status = if failed > 0 {
            ResultStatus::Failed
        } else if skipped > 0 {
            ResultStatus::Skipped
        } else {
            ResultStatus::Passed
        };
        info!(component = "scenario", event = "scenario_completed", scenario_id = %document.scenario.id, status = ?status, virtual_time_ns = completed, "scenario completed");
        self.publish(
            None,
            EventPayload::ScenarioCompleted {
                scenario_id: document.scenario.id.clone(),
                status: status_name(status).to_owned(),
                steps_passed: passed,
                steps_failed: failed,
                steps_skipped: skipped,
            },
        );
        ScenarioResult {
            scenario_id: document.scenario.id.clone(),
            status,
            started_virtual_ns: started,
            completed_virtual_ns: completed,
            duration_virtual_ns: completed.saturating_sub(started),
            steps_total: steps.len(),
            steps_passed: passed,
            steps_failed: failed,
            steps_skipped: skipped,
            steps,
            coverage: self
                .coverage_targets
                .as_ref()
                .map(|targets| self.coverage.report(targets, &targets.scope(document))),
        }
    }

    fn execute(&mut self, action: &ScenarioAction, scenario_deadline: u64) -> Result<(), String> {
        match action {
            ScenarioAction::ResetDevice { device } => self.reset_device(device),
            ScenarioAction::SendSpi {
                device,
                tx,
                save_as,
            } => self.send_spi(device, tx, save_as),
            ScenarioAction::SendI2c {
                device,
                messages,
                save_as,
            } => self.send_i2c(device, messages, save_as),
            ScenarioAction::AdvanceTime { duration_ms } => {
                self.advance_checked(ms_to_ns(*duration_ms)?, scenario_deadline)
            }
            ScenarioAction::EnableFault { fault } => self.runtime.set_fault_enabled(fault, true),
            ScenarioAction::DisableFault { fault } => self.runtime.set_fault_enabled(fault, false),
            ScenarioAction::AssertRegister {
                device,
                register,
                expected,
            } => {
                let actual = self.runtime.read_register(device, register)?;
                ensure(
                    actual == *expected,
                    format!("register '{register}' expected {expected:#X}, got {actual:#X}"),
                )
            }
            ScenarioAction::AssertState { device, expected } => {
                let actual = self
                    .runtime
                    .current_state(device)?
                    .ok_or_else(|| format!("device '{device}' has no state machine"))?;
                ensure(
                    actual == *expected,
                    format!("state expected '{expected}', got '{actual}'"),
                )
            }
            ScenarioAction::AssertResponse { source, expected } => {
                let expected = parse_hex(expected)?;
                match self.results.get(source) {
                    Some(CommandResult::Response { bytes }) => ensure(
                        *bytes == expected,
                        format!(
                            "response mismatch: expected {}, got {}",
                            format_hex(&expected),
                            format_hex(bytes)
                        ),
                    ),
                    Some(CommandResult::Error { code, .. }) => Err(format!(
                        "result '{source}' is error '{code}', not a response"
                    )),
                    None => Err(format!("result '{source}' was not found")),
                }
            }
            ScenarioAction::AssertError {
                source,
                expected_code,
            } => match self.results.get(source) {
                Some(CommandResult::Error { code, .. }) => ensure(
                    code == expected_code,
                    format!("error code expected '{expected_code}', got '{code}'"),
                ),
                Some(CommandResult::Response { .. }) => {
                    Err(format!("result '{source}' is a response, not an error"))
                }
                None => Err(format!("result '{source}' was not found")),
            },
            ScenarioAction::WaitForEvent {
                device,
                event,
                timeout_ms,
            } => self.wait_for_event(
                device.as_deref(),
                event,
                ms_to_ns(*timeout_ms)?,
                scenario_deadline,
            ),
        }
    }

    fn reset_device(&mut self, device: &str) -> Result<(), String> {
        let events = self.runtime.reset_device(device)?;
        self.publish(
            Some(device),
            EventPayload::DeviceReset {
                result: "success".to_owned(),
            },
        );
        self.record_events(events);
        Ok(())
    }

    fn send_spi(&mut self, device: &str, tx: &str, save_as: &str) -> Result<(), String> {
        let bytes = parse_hex(tx)?;
        self.coverage.spi_request(device, &bytes);
        self.publish(
            Some(device),
            EventPayload::TransactionStarted {
                transaction_id: None,
                request: bytes.clone(),
                gpio_output_lines: None,
            },
        );
        let result = match self.runtime.send_spi(device, &bytes) {
            Ok(transfer) => {
                self.publish(
                    Some(device),
                    EventPayload::TransactionCompleted {
                        transaction_id: None,
                        response: transfer.response.clone(),
                        result: "success".to_owned(),
                        error_code: None,
                    },
                );
                if let Some(register) = &transfer.register {
                    self.coverage.register(device, register);
                    self.publish(Some(device), EventPayload::from_register(register));
                }
                self.record_events(observed(device, transfer.events));
                CommandResult::Response {
                    bytes: transfer.response,
                }
            }
            Err(error) => self.failed_transfer(device, &error),
        };
        self.results.insert(save_as.to_owned(), result);
        Ok(())
    }

    fn send_i2c(
        &mut self,
        device: &str,
        messages: &[I2cStepMessage],
        save_as: &str,
    ) -> Result<(), String> {
        let messages = messages
            .iter()
            .map(|message| {
                Ok(match message {
                    I2cStepMessage::Write(bytes) => I2cMessage {
                        read: false,
                        data: parse_hex(bytes)?,
                        read_length: 0,
                    },
                    I2cStepMessage::Read(length) => I2cMessage {
                        read: true,
                        data: Vec::new(),
                        read_length: *length,
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.publish(
            Some(device),
            EventPayload::TransactionStarted {
                transaction_id: None,
                request: messages
                    .iter()
                    .flat_map(|message| message.data.iter().copied())
                    .collect(),
                gpio_output_lines: None,
            },
        );
        let result = match self.runtime.send_i2c(device, &messages) {
            Ok(transfer) => {
                let bytes = transfer.reads.concat();
                self.publish(
                    Some(device),
                    EventPayload::TransactionCompleted {
                        transaction_id: None,
                        response: bytes.clone(),
                        result: "success".to_owned(),
                        error_code: None,
                    },
                );
                for address in transfer.registers {
                    self.coverage.register_address(device, address);
                }
                self.record_events(observed(device, transfer.events));
                CommandResult::Response { bytes }
            }
            Err(error) => self.failed_transfer(device, &error),
        };
        self.results.insert(save_as.to_owned(), result);
        Ok(())
    }

    fn failed_transfer(&mut self, device: &str, error: &DeviceError) -> CommandResult {
        self.publish(
            Some(device),
            EventPayload::TransactionCompleted {
                transaction_id: None,
                response: Vec::new(),
                result: "error".to_owned(),
                error_code: Some(error.code().to_owned()),
            },
        );
        // What the device did before the fault rejected the transfer comes first.
        let unreported = self.runtime.take_unreported_events();
        self.record_events(unreported);
        self.record_events(observed(device, error.fault_event().into_iter().collect()));
        CommandResult::Error {
            code: error.code().to_owned(),
            message: error.to_string(),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    /// Ends a long step of a cancelled run; the step counts as skipped.
    fn check_cancelled(&self) -> Result<(), String> {
        if self.is_cancelled() {
            return Err(SCENARIO_CANCELLED.to_owned());
        }
        Ok(())
    }

    fn advance_checked(&mut self, duration_ns: u64, deadline: u64) -> Result<(), String> {
        let target = self
            .runtime
            .now_ns()
            .checked_add(duration_ns)
            .ok_or_else(|| "virtual time overflow".to_owned())?;
        if target > deadline {
            return Err(SCENARIO_TIMEOUT_WOULD_EXCEED.to_owned());
        }
        // Stopping at every deadline records each event at its own time and in
        // order, so the step size does not show in the run.
        for _ in 0..MAX_DEADLINES_PER_STEP {
            self.check_cancelled()?;
            let next = self
                .runtime
                .next_event_deadline_ns()?
                .filter(|next| *next < target);
            let now = self.runtime.now_ns();
            let events = self
                .runtime
                .advance_time(next.unwrap_or(target).saturating_sub(now))?;
            self.record_events(events);
            if next.is_none() {
                return Ok(());
            }
        }
        Err(format!(
            "more than {MAX_DEADLINES_PER_STEP} scheduled deadlines in one advance_time step; use shorter steps or a longer device interval"
        ))
    }

    fn wait_for_event(
        &mut self,
        device: Option<&str>,
        kind: &str,
        timeout_ns: u64,
        scenario_deadline: u64,
    ) -> Result<(), String> {
        let local_deadline = self
            .runtime
            .now_ns()
            .saturating_add(timeout_ns)
            .min(scenario_deadline);
        let mut ended = false;
        loop {
            self.check_cancelled()?;
            if let Some(index) = self
                .events
                .iter()
                .enumerate()
                .skip(self.event_cursor)
                .find_map(|(index, observed)| {
                    event_matches(observed, device, kind).then_some(index)
                })
            {
                self.event_cursor = index + 1;
                return Ok(());
            }
            if ended {
                return Err(event_timeout_message(kind));
            }
            let next = self
                .runtime
                .next_event_deadline_ns()?
                .filter(|next| *next <= local_deadline);
            // Without a deadline in time this is the last advance; the events
            // that it returns still count.
            ended = next.is_none();
            let now = self.runtime.now_ns();
            let events = self
                .runtime
                .advance_time(next.unwrap_or(local_deadline).saturating_sub(now))?;
            self.record_events(events);
        }
    }

    fn record_events(&mut self, events: Vec<ObservedEvent>) {
        for observed in &events {
            self.coverage.event(&observed.device_id, &observed.event);
            self.publish(
                Some(&observed.device_id),
                EventPayload::from_device_event(&observed.event),
            );
        }
        self.events.extend(events);
    }

    fn publish(&self, device_id: Option<&str>, payload: EventPayload) {
        if let Some(bus) = &self.event_bus {
            let _ = bus.publish(EventDraft {
                virtual_time_ns: self.runtime.now_ns(),
                device_id: device_id.map(str::to_owned),
                scenario_run_id: self.scenario_run_id.clone(),
                payload,
            });
        }
    }
}

/// Deadlines one `advance_time` step may pass before it fails instead of
/// running for hours, for example on a microsecond interval over an hour.
const MAX_DEADLINES_PER_STEP: usize = 1_000_000;
const SCENARIO_CANCELLED: &str = "scenario cancelled";
const SCENARIO_TIMEOUT_EXCEEDED: &str = "scenario timeout exceeded";
const SCENARIO_TIMEOUT_WOULD_EXCEED: &str = "scenario timeout would be exceeded";

fn event_timeout_message(kind: &str) -> String {
    format!("event '{kind}' was not observed before timeout")
}

fn is_timeout_error(error: &str) -> bool {
    error == SCENARIO_TIMEOUT_EXCEEDED
        || error == SCENARIO_TIMEOUT_WOULD_EXCEED
        || (error.starts_with("event '") && error.ends_with("was not observed before timeout"))
}

fn classify_failure(action: &ScenarioAction, error: &str) -> StepFailureKind {
    if is_timeout_error(error) {
        return StepFailureKind::Timeout;
    }
    let assertion_failed = match action {
        ScenarioAction::AssertRegister { .. } => {
            error.starts_with("register '") && error.contains(" expected ")
        }
        ScenarioAction::AssertState { .. } => error.starts_with("state expected "),
        ScenarioAction::AssertResponse { .. } => {
            error.starts_with("response mismatch:") || error.contains("not a response")
        }
        ScenarioAction::AssertError { .. } => {
            error.starts_with("error code expected ")
                || error.contains("is a response, not an error")
        }
        _ => false,
    };
    if assertion_failed {
        StepFailureKind::Assertion
    } else {
        StepFailureKind::Execution
    }
}

fn observed(device: &str, events: Vec<DeviceEvent>) -> Vec<ObservedEvent> {
    events
        .into_iter()
        .map(|event| ObservedEvent {
            device_id: device.to_owned(),
            event,
        })
        .collect()
}

fn event_matches(observed: &ObservedEvent, device: Option<&str>, kind: &str) -> bool {
    device.is_none_or(|device| device == observed.device_id) && observed.event.kind() == kind
}

fn ensure(condition: bool, message: String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message) }
}

fn status_name(status: ResultStatus) -> &'static str {
    match status {
        ResultStatus::Passed => "passed",
        ResultStatus::Failed => "failed",
        ResultStatus::Skipped => "skipped",
    }
}

fn ms_to_ns(ms: u64) -> Result<u64, String> {
    ms.checked_mul(1_000_000)
        .ok_or_else(|| "duration overflows nanoseconds".to_owned())
}

fn parse_hex(input: &str) -> Result<Vec<u8>, String> {
    let compact = input.split_ascii_whitespace().collect::<String>();
    if compact.is_empty() || compact.len() % 2 != 0 {
        return Err(format!("invalid hex bytes '{input}'"));
    }
    (0..compact.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&compact[index..index + 2], 16)
                .map_err(|_| format!("invalid hex bytes '{input}'"))
        })
        .collect()
}

fn format_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn log_step(
    scenario_id: &str,
    step_id: &str,
    action: &str,
    status: ResultStatus,
    started: u64,
    completed: u64,
    error: Option<&str>,
) {
    match error {
        None => {
            info!(component = "scenario", event = "scenario_step_completed", scenario_id, step_id, action, status = ?status, started_virtual_ns = started, completed_virtual_ns = completed, "scenario step completed");
        }
        Some(error) => {
            warn!(component = "scenario", event = "scenario_step_completed", scenario_id, step_id, action, status = ?status, started_virtual_ns = started, completed_virtual_ns = completed, error, "scenario step failed");
        }
    }
}
