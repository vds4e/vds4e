# 0016: Run behavior flows on I2C devices

- Status: Accepted
- Date: 2026-12-29

## Context

ADR 0007 compiles behavior flows into a state machine and signal graph, but only
the generic SPI runtime executed them. A flow on an I2C package loaded without
an error and had no effect. A sensor whose reading changes over time could not
be modelled.

The live server also ran due events from its pump only when a topology was
attached. Without one, a scheduled event waited for the next bus transaction.

## Decision

1. **One behavior runtime.** State machine, signal graph and scheduled work move
   out of the SPI runtime into a shared component. `generic-spi-command` and
   `generic-i2c-register` both use it.
2. **I2C runs scheduled events only.** Register accesses send no events. Due
   events are applied before a transfer, so a burst read sees one state.
3. **Faults win.** A register held by `stuck_at` keeps its value when a state
   action writes it. `target.state` and `delay` faults stay rejected on I2C.
4. **Unsupported drivers fail loudly.** A behavior flow on any other driver is a
   package load error.
5. **The pump always runs** and publishes the events it applies.
6. **Cancelled means cancelled.** Work of a state that was left earlier in the
   same batch of due events does not run. A guard that rejects a scheduled event
   is not an error of the transaction that happened to run it.

## Alternatives

- **A second state machine inside the I2C runtime.** Rejected: two copies of
  cancellation and timing rules would drift.
- **Send events on register writes.** Deferred: it needs a declared mapping from
  a register or bit to an event.
- **Let a Timer node start a state.** Deferred here; decided in
  [0018](0018-let-timing-nodes-start-states.md).

## Consequences

- Sensor packages can change their readings without application traffic.
- SPI devices complete timed operations at their deadline without a topology.
- Each state transition is a stored domain event. A flow that changes state every
  few milliseconds fills the event history.

## Migration impact

Packages for other drivers that declared a behavior flow no longer load; the flow
never ran. SPI and I2C packages need no change.
