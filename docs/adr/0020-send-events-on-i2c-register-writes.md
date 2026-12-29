# 0020: Send events on I2C register writes

- Status: Accepted
- Date: 2026-12-29

## Context

[ADR 0016](0016-run-behavior-flows-on-i2c-devices.md) runs only scheduled events on
I2C devices. It deferred events on register writes because they need a declared
mapping from a register to an event. Without them an application cannot start
anything: a sensor in forced mode never begins a conversion.

SPI models already have such a mapping: a command names the `event` it sends.

## Decision

This replaces decision 2 of ADR 0016; the rest of that record stays valid.

1. **A register can declare `write_event`** in `model/device.yaml`:

   ```yaml
   - { name: ctrl_meas, address: 0xF4, width_bits: 8, reset_value: 0, access: rw, write_event: measure }
   ```

2. **The flow needs nothing new.** A transition uses the event as its trigger
   (`trigger_type: command`). A register guard selects the bits that matter, for
   example `ctrl_meas` with mask `0x03` equal to `0x01`.
3. **Every accepted write sends the event**, after the value is stored and stuck-at
   faults are applied, also when the value did not change. In a burst, each byte
   sends the event of its own register in order. A write that a fault rejects sends
   nothing. If a later byte fails, the earlier bytes stay written, and the state
   changes they caused are reported with the next result of the device.
4. **An event that the state or guard does not accept has no effect.** The transfer
   succeeds. This differs from SPI commands, which fail: a sensor acknowledges a
   register write that starts nothing.
5. **Only bus writes send events.** State actions and the register control API do
   not.
6. **`write_event` elsewhere is a load error**: on another driver or on a read-only
   register.

## Alternatives

- **Send an implicit event such as `write:ctrl_meas` for every write.** Rejected: it
  makes register names part of the flow vocabulary, and SPI declares its events.
- **Declare events per bit or value.** Rejected: guards already express this.
- **A new trigger type or node in the flow.** Rejected: existing transitions suffice.

## Consequences

- Forced measurements, start bits and soft resets into a state can be modelled
  without device-specific code.
- The server does not report a misspelled event name, because an event without an
  accepting transition is valid. The behavior editor warns about a trigger name
  that no register declares.
- The event is part of the package's model. The web editor cannot add it to a
  register; the author edits `model/device.yaml`.

## Migration impact

None. Packages without `write_event` behave as before. Older versions of VDS4E
refuse a model that uses it.
