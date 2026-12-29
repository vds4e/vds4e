# 0019: Run device events at their deadline

- Status: Accepted
- Date: 2026-12-29

## Context

A clock step ran all due events at the end of the step. An event that a running
event scheduled waited for the next step, and its delay counted from the end of the
step. An Interval of 10 ms ran once in a step of 100 ms and ten times in ten steps
of 10 ms, so a scenario result depended on how its author split the time. On the
live server, every late wake-up of the event pump delayed a periodic event further.

## Decision

1. **An event runs at its own deadline.** Its timestamp, and the delay of events it
   schedules, count from that deadline, not from the time at which it was noticed.
2. **One order for the whole registry.** `run_due_events` goes from deadline to
   deadline over all devices and delayed connections, runs what is due there, and
   propagates signals before it goes on. Equal deadlines run in device-id order and,
   within a device, in the order in which they were scheduled.
3. **Events are taken one at a time**, so an event can cancel or add work within
   the same step.
4. **A loop without delay is an error.** After 1000 behavior events of one device at
   one instant the device reports `timing_error` and drops the remaining behavior
   events of that instant. Other work of that instant, such as the end of a flash
   operation, still runs. One instant is the only place where a loop has no end,
   because any delay moves virtual time forward.
5. **`advance_time` stops at every deadline**, so a scenario records each event at
   its own time. A step that passes more than 1,000,000 deadlines fails. Cancelling
   the run also ends a long step, at the next deadline.
6. **A long pause is not replayed.** When a run of the live pump finds more than 256
   instants due, for example after the process was suspended, all work that is still
   late becomes due at the current time and continues from there. It keeps the order
   of its old deadlines. Work that is on time does not move, so neither a fast
   Interval nor a device that a transaction already brought up to date affects other
   devices. No lock is held between two instants. Scenarios never reach this limit,
   because of decision 5.
7. **A failing device does not stop the others.** Every device runs, and the first
   error is returned at the end. Events that ran before an error are reported: the
   live server publishes them at once, a scenario reports them with the step that
   failed, and other callers get them with the next successful result of the device
   or registry. The event of a fault that rejects a transfer is not among them,
   because the error carries that fault. The live server and a scenario build the
   event from the error with the same conversion, `DeviceError::fault_event`, and
   publish it once; a scenario does so within the step that sent the transfer,
   after the events that ran before the fault. If the transfer itself succeeds and
   only the signal propagation after it fails, its events are lost; no built-in
   device model can cause that.
8. **A client orders events by virtual time.** The event pump publishes a device
   event before the signals it changes. A transaction or a scenario step can publish
   a signal before the device event that caused it. Every event carries its own
   deadline as virtual time.

## Alternatives

- **Repeat only Interval nodes within a step.** Rejected: a cycle of delayed
  transitions has the same problem.
- **Replay a pause completely.** Rejected: an hour at 1 ms is 3.6 million events in
  the event stream and history.
- **Replay a pause in portions.** Rejected: the event stream would show the past for
  a long time while applications already use the device.
- **Report an error after a long pause.** Rejected: an application would see a
  failed transfer because the workstation was busy.

## Consequences

- Splitting a time step does not change a scenario result.
- Periodic events on the live server keep their period and do not drift.
- After a pause of up to 256 instants the event stream receives them at once.
- A period of a few microseconds costs more on the live server than before: the
  pump used to run it at most once per millisecond.
- A transaction applies only its own device's overdue events first. Signals that
  changed and changed back in that time do not reach a connected GPIO line.

## Migration impact

Scenarios that advance time in steps longer than a repeating delay now see every
repetition; a final state that relied on one repetition per step can differ. The
`Device` trait has two new methods with defaults, so existing implementations
compile and behave as before.
