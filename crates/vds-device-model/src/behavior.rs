//! State-machine and signal-graph execution shared by the device runtimes.

use std::collections::BTreeMap;

use vds_core::{
    device::{DeviceError, StateErrorCode},
    event::{DeviceEvent, EventId, EventScheduler},
    state_machine::{DelayedEventDefinition, StateMachine, StateMachineError, TransitionOutcome},
};
use vds_registers::RegisterEngine;

use crate::{
    ModelError, SignalExecution, SignalGraph, SignalValue,
    validation::{apply_actions, evaluate_guard, map_state_machine_error, state_failure},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeviceAction {
    SetRegister {
        address: u64,
        value: u64,
        mask: Option<u64>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeviceGuard {
    RegisterEquals {
        address: u64,
        equals: u64,
        mask: Option<u64>,
    },
}

/// Work the current state scheduled for later.
pub(crate) enum BehaviorEvent {
    State {
        event: String,
    },
    Signal {
        node_id: String,
        value: SignalValue,
        delay_ns: u64,
        repeat: bool,
    },
}

/// Runs a device's state machine and signal graph on its register map and
/// scheduler. The generic `P` of its methods is the device's scheduler payload.
#[derive(Default)]
pub(crate) struct BehaviorRuntime {
    machine: Option<StateMachine<DeviceAction, DeviceGuard>>,
    graph: Option<SignalGraph>,
    /// Scheduled work owned by the current state; cancelled when it exits.
    pending: Vec<EventId>,
    /// Event sent by an application write, by register address.
    write_events: BTreeMap<u64, String>,
}

impl BehaviorRuntime {
    pub(crate) fn new(
        machine: Option<StateMachine<DeviceAction, DeviceGuard>>,
        graph: Option<SignalGraph>,
    ) -> Self {
        Self {
            machine,
            graph,
            pending: Vec::new(),
            write_events: BTreeMap::new(),
        }
    }

    /// Lets writes of these register addresses send events.
    pub(crate) fn with_write_events(mut self, write_events: BTreeMap<u64, String>) -> Self {
        self.write_events = write_events;
        self
    }

    /// The event that an application write to this register sends.
    pub(crate) fn write_event(&self, address: u64) -> Option<&str> {
        self.write_events.get(&address).map(String::as_str)
    }

    pub(crate) fn current_state(&self) -> Option<&str> {
        self.machine.as_ref().map(StateMachine::current_state)
    }

    /// Applies the initial state's entry effects.
    pub(crate) fn initialize<P: From<BehaviorEvent>>(
        &mut self,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
    ) -> Result<(), ModelError> {
        let Some(machine) = &self.machine else {
            return Ok(());
        };
        let activation = machine.current_activation()?;
        apply_actions(registers, &activation.entry_actions)
            .and_then(|()| {
                self.enter(
                    &activation.state,
                    &activation.delayed_events,
                    scheduler,
                    now_ns,
                )
            })
            .map_err(|error| ModelError::StateInitialization(error.to_string()))
    }

    /// Runs scheduled work that became due. Work whose state exited in the
    /// meantime, even earlier in the same batch, is ignored.
    pub(crate) fn run_scheduled<P: From<BehaviorEvent>>(
        &mut self,
        id: EventId,
        event: BehaviorEvent,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
        emitted: &mut Vec<DeviceEvent>,
    ) -> Result<(), DeviceError> {
        let Some(index) = self.pending.iter().position(|pending| *pending == id) else {
            return Ok(());
        };
        self.pending.swap_remove(index);
        match event {
            BehaviorEvent::State { event } => {
                match self.dispatch(&event, registers, scheduler, now_ns, emitted) {
                    // The guard decides whether the timer has an effect. This is
                    // not a failure of whichever transaction runs due events.
                    Err(DeviceError::State(failure))
                        if failure.code == StateErrorCode::GuardRejected =>
                    {
                        Ok(())
                    }
                    result => result,
                }
            }
            BehaviorEvent::Signal {
                node_id,
                value,
                delay_ns,
                repeat,
            } => {
                let execution = self
                    .graph
                    .as_mut()
                    .ok_or_else(|| {
                        DeviceError::InvalidRequest("signal graph is unavailable".to_owned())
                    })?
                    .resume(&node_id, value.clone())
                    .map_err(DeviceError::InvalidRequest)?;
                self.schedule_signals(execution, scheduler, now_ns)?;
                let state_event = self
                    .graph
                    .as_ref()
                    .filter(|_| value == SignalValue::Bool(true))
                    .and_then(|graph| graph.state_event(&node_id))
                    .map(str::to_owned);
                if let Some(event) = state_event {
                    // Leaving the state also ends a repeating signal.
                    return self.dispatch(&event, registers, scheduler, now_ns, emitted);
                }
                if repeat {
                    self.schedule_signal(
                        BehaviorEvent::Signal {
                            node_id,
                            value,
                            delay_ns,
                            repeat,
                        },
                        delay_ns,
                        scheduler,
                        now_ns,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// Sends an event to the state machine; a device without one ignores it.
    pub(crate) fn dispatch<P: From<BehaviorEvent>>(
        &mut self,
        event: &str,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
        emitted: &mut Vec<DeviceEvent>,
    ) -> Result<(), DeviceError> {
        let Some(machine) = &mut self.machine else {
            return Ok(());
        };
        let outcome = machine
            .dispatch(event, |guard| evaluate_guard(registers, guard))
            .map_err(|error| map_state_machine_error(&error))?;
        self.apply_transition(outcome, registers, scheduler, now_ns, emitted)
    }

    /// Sends the event declared for a register the application has written. The
    /// write itself succeeded, so an event that the current state or a guard
    /// does not accept has no effect.
    pub(crate) fn register_written<P: From<BehaviorEvent>>(
        &mut self,
        address: u64,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
        emitted: &mut Vec<DeviceEvent>,
    ) -> Result<(), DeviceError> {
        let Some(event) = self.write_events.get(&address).cloned() else {
            return Ok(());
        };
        match self.dispatch(&event, registers, scheduler, now_ns, emitted) {
            Err(DeviceError::State(failure))
                if matches!(
                    failure.code,
                    StateErrorCode::InvalidEvent | StateErrorCode::GuardRejected
                ) =>
            {
                Ok(())
            }
            result => result,
        }
    }

    /// Returns to the initial state after the device cleared its scheduler.
    pub(crate) fn reset<P: From<BehaviorEvent>>(
        &mut self,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
    ) -> Result<Vec<DeviceEvent>, DeviceError> {
        let mut emitted = Vec::new();
        self.pending.clear();
        if let Some(machine) = &mut self.machine {
            let outcome = machine
                .reset()
                .map_err(|error: StateMachineError| map_state_machine_error(&error))?;
            self.apply_transition(outcome, registers, scheduler, now_ns, &mut emitted)?;
        }
        Ok(emitted)
    }

    /// Forgets scheduled work after the device cleared its scheduler.
    pub(crate) fn forget_scheduled(&mut self) {
        self.pending.clear();
    }

    fn apply_transition<P: From<BehaviorEvent>>(
        &mut self,
        outcome: TransitionOutcome<DeviceAction>,
        registers: &mut RegisterEngine,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
        emitted: &mut Vec<DeviceEvent>,
    ) -> Result<(), DeviceError> {
        for event_id in self.pending.drain(..) {
            scheduler.cancel(event_id);
        }
        apply_actions(registers, &outcome.exit_actions)?;
        apply_actions(registers, &outcome.entry_actions)?;
        self.enter(
            &outcome.to_state,
            &outcome.delayed_events,
            scheduler,
            now_ns,
        )?;
        emitted.push(DeviceEvent::StateTransition {
            from_state: outcome.from_state,
            to_state: outcome.to_state,
            trigger: outcome.trigger,
            virtual_time_ns: now_ns,
            result: "success",
        });
        Ok(())
    }

    /// Schedules the state's delayed events and starts its signal roots.
    fn enter<P: From<BehaviorEvent>>(
        &mut self,
        state: &str,
        delayed_events: &[DelayedEventDefinition],
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
    ) -> Result<(), DeviceError> {
        for delayed in delayed_events {
            let failure = |message: &str| {
                state_failure(
                    StateErrorCode::ActionFailed,
                    "",
                    Some(&delayed.event),
                    message,
                )
            };
            let deadline_ns = now_ns
                .checked_add(delayed.delay_ns)
                .ok_or_else(|| failure("delayed state event deadline overflows virtual time"))?;
            let event = BehaviorEvent::State {
                event: delayed.event.clone(),
            };
            let event_id = scheduler
                .schedule_at(deadline_ns, event.into())
                .map_err(|error| failure(&error.to_string()))?;
            self.pending.push(event_id);
        }
        let Some(graph) = &mut self.graph else {
            return Ok(());
        };
        let execution = graph
            .activate_state(state)
            .map_err(DeviceError::InvalidRequest)?;
        self.schedule_signals(execution, scheduler, now_ns)
    }

    fn schedule_signals<P: From<BehaviorEvent>>(
        &mut self,
        execution: SignalExecution,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
    ) -> Result<(), DeviceError> {
        for signal in execution.scheduled {
            let delay_ns = signal.delay_ns;
            let event = BehaviorEvent::Signal {
                node_id: signal.node_id,
                value: signal.value,
                delay_ns,
                repeat: signal.repeat,
            };
            self.schedule_signal(event, delay_ns, scheduler, now_ns)?;
        }
        Ok(())
    }

    fn schedule_signal<P: From<BehaviorEvent>>(
        &mut self,
        event: BehaviorEvent,
        delay_ns: u64,
        scheduler: &mut EventScheduler<P>,
        now_ns: u64,
    ) -> Result<(), DeviceError> {
        let deadline = now_ns
            .checked_add(delay_ns)
            .ok_or_else(|| DeviceError::InvalidRequest("signal deadline overflow".to_owned()))?;
        let event_id = scheduler
            .schedule_at(deadline, event.into())
            .map_err(|error| DeviceError::InvalidRequest(error.to_string()))?;
        self.pending.push(event_id);
        Ok(())
    }
}
