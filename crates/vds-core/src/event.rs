//! Deterministic virtual-time event scheduling.

use std::collections::{BTreeMap, HashMap};

use crate::device::RegisterTrace;

/// Events one device may run at a single virtual instant. More means that they
/// keep scheduling each other without delay.
pub const MAX_EVENTS_PER_INSTANT: usize = 1_000;
/// Overdue instants that are replayed exactly. After a longer pause the rest of
/// the pause is skipped, see [`DueEvents`].
pub const MAX_CATCH_UP_INSTANTS: usize = 256;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct EventId(u64);

/// One due event returned from the generic scheduler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledEvent<E> {
    pub id: EventId,
    pub deadline_ns: u64,
    pub payload: E,
}

/// Deadline, order among equal deadlines, and event id. The order is the
/// deadline before [`EventScheduler::skip_overdue`] moved the event.
type EventKey = (u64, u64, EventId);

/// Generic deterministic one-shot scheduler.
///
/// The monotonically increasing event id is also the equal-deadline sequence,
/// so draining a `BTreeMap` preserves insertion order deterministically.
#[derive(Debug)]
pub struct EventScheduler<E> {
    next_id: u64,
    events: BTreeMap<EventKey, E>,
    locations: HashMap<EventId, EventKey>,
}

impl<E> Default for EventScheduler<E> {
    fn default() -> Self {
        Self {
            next_id: 1,
            events: BTreeMap::new(),
            locations: HashMap::new(),
        }
    }
}

impl<E> EventScheduler<E> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Schedules a one-shot payload at an absolute virtual deadline.
    ///
    /// # Errors
    ///
    /// Returns an error if the event-id sequence is exhausted.
    pub fn schedule_at(&mut self, deadline_ns: u64, payload: E) -> Result<EventId, SchedulerError> {
        let id = EventId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(SchedulerError::EventIdExhausted)?;
        self.insert((deadline_ns, deadline_ns, id), payload);
        Ok(id)
    }

    fn insert(&mut self, key: EventKey, payload: E) {
        self.events.insert(key, payload);
        self.locations.insert(key.2, key);
    }

    pub fn cancel(&mut self, event_id: EventId) -> bool {
        self.locations
            .remove(&event_id)
            .and_then(|key| self.events.remove(&key))
            .is_some()
    }

    /// Removes and returns every event due at or before `now_ns`.
    pub fn drain_due(&mut self, now_ns: u64) -> Vec<ScheduledEvent<E>> {
        let mut due = Vec::new();
        while self
            .next_deadline_ns()
            .is_some_and(|deadline| deadline <= now_ns)
        {
            due.extend(self.pop_first());
        }
        due
    }

    fn pop_first(&mut self) -> Option<ScheduledEvent<E>> {
        let ((deadline_ns, _, id), payload) = self.events.pop_first()?;
        self.locations.remove(&id);
        Some(ScheduledEvent {
            id,
            deadline_ns,
            payload,
        })
    }

    /// Skips a pause: events due before `to_ns` become due at `to_ns` and keep
    /// their order. Later events stay as they are.
    pub fn skip_overdue(&mut self, to_ns: u64) {
        let on_time = self.events.split_off(&(to_ns, 0, EventId(0)));
        for ((deadline_ns, _, id), payload) in std::mem::replace(&mut self.events, on_time) {
            self.insert((to_ns, deadline_ns, id), payload);
        }
    }

    /// Drops the events due at or before `now_ns` that match `discard`.
    fn discard_due(&mut self, now_ns: u64, discard: fn(&E) -> bool) {
        let ids = self
            .events
            .range(..=(now_ns, u64::MAX, EventId(u64::MAX)))
            .filter(|(_, payload)| discard(payload))
            .map(|((.., id), _)| *id)
            .collect::<Vec<_>>();
        for id in ids {
            self.cancel(id);
        }
    }

    pub fn clear(&mut self) -> usize {
        let count = self.events.len();
        self.events.clear();
        self.locations.clear();
        count
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    #[must_use]
    pub fn next_deadline_ns(&self) -> Option<u64> {
        self.events
            .first_key_value()
            .map(|((deadline, ..), _)| *deadline)
    }
}

/// Takes due events out of a scheduler one at a time and in deadline order, so
/// events that running events schedule or cancel are taken into account.
///
/// Each event has to run at its own deadline, not at the current time; then one
/// long step has the same effect as many short ones. When more than
/// [`MAX_CATCH_UP_INSTANTS`] instants are overdue, the events that are still late
/// become due now, see [`EventScheduler::skip_overdue`].
#[derive(Debug)]
pub struct DueEvents {
    until_ns: u64,
    instant_ns: Option<u64>,
    instants: usize,
    events_at_instant: usize,
}

impl DueEvents {
    #[must_use]
    pub const fn new(until_ns: u64) -> Self {
        Self {
            until_ns,
            instant_ns: None,
            instants: 0,
            events_at_instant: 0,
        }
    }

    /// Removes the next due event; `None` when nothing is due any more.
    /// `can_loop` tells which events can schedule each other.
    ///
    /// # Errors
    ///
    /// Returns an error when such events keep scheduling each other at one
    /// instant. The remaining ones of that instant are dropped, which ends the
    /// loop; other work stays scheduled.
    pub fn pop<E>(
        &mut self,
        scheduler: &mut EventScheduler<E>,
        can_loop: fn(&E) -> bool,
    ) -> Result<Option<ScheduledEvent<E>>, SchedulerError> {
        let Some(mut deadline_ns) = scheduler
            .next_deadline_ns()
            .filter(|deadline| *deadline <= self.until_ns)
        else {
            return Ok(None);
        };
        if self.instant_ns != Some(deadline_ns) {
            self.instants += 1;
            if self.instants > MAX_CATCH_UP_INSTANTS {
                scheduler.skip_overdue(self.until_ns);
                deadline_ns = self.until_ns;
            }
            self.instant_ns = Some(deadline_ns);
            self.events_at_instant = 0;
        }
        let event = scheduler.pop_first();
        if event.as_ref().is_some_and(|event| can_loop(&event.payload)) {
            self.events_at_instant += 1;
            if self.events_at_instant > MAX_EVENTS_PER_INSTANT {
                scheduler.discard_due(deadline_ns, can_loop);
                return Err(SchedulerError::EndlessLoop { deadline_ns });
            }
        }
        Ok(event)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SchedulerError {
    #[error("scheduled event id space is exhausted")]
    EventIdExhausted,

    #[error(
        "more than {MAX_EVENTS_PER_INSTANT} scheduled events ran at {deadline_ns} ns without virtual time advancing; the behavior loops without a delay"
    )]
    EndlessLoop { deadline_ns: u64 },
}

/// Observable device timing events emitted at operation boundaries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeviceEvent {
    OperationStarted {
        command: String,
        scheduled_duration_ns: u64,
        started_at_ns: u64,
        busy: bool,
    },
    OperationCompleted {
        command: String,
        scheduled_duration_ns: u64,
        started_at_ns: u64,
        completed_at_ns: u64,
        busy: bool,
        register: RegisterTrace,
        result: &'static str,
    },
    StateTransition {
        from_state: String,
        to_state: String,
        trigger: String,
        virtual_time_ns: u64,
        result: &'static str,
    },
    FaultTriggered {
        fault_id: String,
        command: String,
        trigger: &'static str,
        trigger_count: u64,
        action: &'static str,
        virtual_time_ns: u64,
        result: &'static str,
    },
    FaultDelayCompleted {
        fault_id: String,
        command: String,
        scheduled_duration_ns: u64,
        started_at_ns: u64,
        completed_at_ns: u64,
    },
}

impl DeviceEvent {
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::OperationStarted { .. } => "device_operation_started",
            Self::OperationCompleted { .. } => "device_operation_completed",
            Self::StateTransition { .. } => "state_transition",
            Self::FaultTriggered { .. } => "fault_triggered",
            Self::FaultDelayCompleted { .. } => "fault_delay_completed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DueEvents, EventScheduler, MAX_EVENTS_PER_INSTANT, SchedulerError};

    #[test]
    fn events_do_not_fire_early() {
        let mut scheduler = EventScheduler::new();
        scheduler
            .schedule_at(10, "event")
            .expect("event should schedule");

        assert!(scheduler.drain_due(9).is_empty());
    }

    #[test]
    fn events_fire_at_the_exact_deadline() {
        let mut scheduler = EventScheduler::new();
        scheduler
            .schedule_at(10, "event")
            .expect("event should schedule");

        assert_eq!(scheduler.drain_due(10)[0].payload, "event");
    }

    #[test]
    fn same_deadline_events_preserve_insertion_order() {
        let mut scheduler = EventScheduler::new();
        for payload in ["first", "second", "third"] {
            scheduler
                .schedule_at(10, payload)
                .expect("event should schedule");
        }

        let payloads = scheduler
            .drain_due(10)
            .into_iter()
            .map(|event| event.payload)
            .collect::<Vec<_>>();
        assert_eq!(payloads, ["first", "second", "third"]);
    }

    #[test]
    fn skipping_a_pause_moves_only_late_events_and_keeps_their_order() {
        let mut scheduler = EventScheduler::new();
        for (deadline, payload) in [
            (300, "later"),
            (100, "on time"),
            (20, "second"),
            (10, "first"),
        ] {
            scheduler.schedule_at(deadline, payload).unwrap();
        }
        let cancelled = scheduler.schedule_at(15, "cancelled").unwrap();
        scheduler.skip_overdue(100);
        assert!(scheduler.cancel(cancelled));
        let due = scheduler
            .drain_due(300)
            .into_iter()
            .map(|event| (event.deadline_ns, event.payload))
            .collect::<Vec<_>>();
        assert_eq!(
            due,
            [
                (100, "first"),
                (100, "second"),
                (100, "on time"),
                (300, "later")
            ]
        );
    }

    #[test]
    fn an_endless_loop_drops_only_the_events_that_loop() {
        let mut scheduler = EventScheduler::new();
        for _ in 0..=MAX_EVENTS_PER_INSTANT {
            scheduler.schedule_at(10, "loop").unwrap();
        }
        scheduler.schedule_at(10, "commit").unwrap();
        scheduler.schedule_at(10, "loop").unwrap();
        let can_loop = |payload: &&str| *payload == "loop";
        let mut due = DueEvents::new(10);
        let error = loop {
            match due.pop(&mut scheduler, can_loop) {
                Ok(event) => assert_eq!(event.unwrap().payload, "loop"),
                Err(error) => break error,
            }
        };
        assert_eq!(error, SchedulerError::EndlessLoop { deadline_ns: 10 });
        let next = due.pop(&mut scheduler, can_loop).unwrap().unwrap();
        assert_eq!(next.payload, "commit");
        assert!(scheduler.is_empty());
    }

    #[test]
    fn cancelled_events_do_not_execute() {
        let mut scheduler = EventScheduler::new();
        let cancelled = scheduler
            .schedule_at(10, "cancelled")
            .expect("event should schedule");
        scheduler
            .schedule_at(10, "kept")
            .expect("event should schedule");

        assert!(scheduler.cancel(cancelled));
        assert_eq!(scheduler.drain_due(10)[0].payload, "kept");
    }
}
