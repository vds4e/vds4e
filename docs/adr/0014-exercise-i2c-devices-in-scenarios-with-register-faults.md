# 0014: Exercise I2C devices in scenarios with register faults

- Status: Accepted; the statement that this runtime has no scheduler or state
  machine is superseded by [0016](0016-run-behavior-flows-on-i2c-devices.md)
- Date: 2026-12-28

## Context

Scenarios could only drive SPI devices: `send_spi` was the one bus action. An
I2C package could ship scenarios, but they could not exchange a byte with the
device. The generic I2C register runtime also had no fault support, so error
handling in I2C applications could not be tested deterministically.

ADR 0003 defines fault evaluation for SPI commands. I2C register devices have
no opcodes; an application selects a register with a pointer write and then
reads or writes bytes.

## Decision

1. **One action, one atomic transfer.** `send_i2c` carries an ordered
   `messages` list of `write: "<hex>"` and `read: <count>` entries. The list
   maps to one `I2C_RDWR` transfer and follows its Linux limits: 1 to 42
   messages and a 16-bit read length. The CUSE adapter itself accepts at most
   4096 bytes per message. `save_as` stores all bytes read, in
   order. The target is the device ID; bus addresses stay in the adapter.

2. **Faults target register bytes.** On `generic-i2c-register` models
   `target.command` is `i2c_read` or `i2c_write`, optionally narrowed with
   `target.register`. A fault is evaluated for each register byte the transfer
   touches. Trigger counting and priority follow ADR 0003.

3. **Actions keep their SPI meaning.** `return_error`, `timeout` and `drop`
   abort the transfer. `corrupt_response` applies to reads.
   `force_register_value` changes the register once; `stuck_at` holds it until
   device reset, or across resets when the fault is persistent. `delay` and `target.state` are rejected at load time, because
   this runtime has neither a scheduler nor a state machine.

4. **Coverage includes I2C.** ADR 0013 metrics count registers touched by
   `send_i2c`, and faults that made a transfer fail.

## Alternatives

- **A register-level action such as `read_register`.** Rejected: it would hide
  the pointer write, repeated start and burst behaviour that drivers depend on.
- **A bus-neutral `transfer` action.** Rejected: SPI wire settings and I2C
  message boundaries have little in common, and a merged schema validates less.
- **Evaluate faults once per transfer.** Rejected: a burst read could not
  corrupt or fail on one specific register.

## Consequences

- I2C packages can ship meaningful scenarios. The BME280 package covers each
  of its declared faults this way.
- A burst read evaluates a fault without `target.register` once per byte, so
  `first_n` counts bytes, not transfers. Name a register to count accesses to it.
- GPIO and UART still have no scenario bus action.

## Migration impact

Additive for scenario documents and I2C models. `Device::transfer_i2c` now
returns the bytes read together with the registers touched and fault events,
which affects Rust code implementing the trait outside this repository.
