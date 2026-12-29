# 0018: Let timing nodes start states

- Status: Accepted
- Date: 2026-12-29

## Context

A state change after a time had to be a delay on a transition edge. Authors drew
State → Timer → State instead, and the editor refused the second connection. The
output of a timing node could only reach logic and File nodes, so it could not
affect the device's registers.

## Decision

1. **Timer, Delay, Timeout and Interval can start one state** through a signal
   edge into that state.
2. **It compiles to a state-machine transition.** Every state whose signals reach
   the node gets a transition with the event `signal:<node-id>`. The node sends
   that event when it emits `true`. Cancellation on state exit, coverage and the
   event log work as for any other transition.
3. **Logic and File nodes cannot start a state.** They emit while a state is being
   entered; a loop of such states would never end.
4. **Durations must be positive.** A zero duration would allow the same loop.

## Alternatives

- **Rewrite the timer to a delayed transition.** Rejected: a Timer that also feeds
  File Write would be cancelled before it writes.
- **Allow several target states per node.** Rejected: the first would win silently.

## Consequences

- Delayed transitions stay; both forms can be mixed in one flow.
- Guards remain a property of transition edges.

## Migration impact

Flows with a zero duration no longer load. All other flows behave as before.
