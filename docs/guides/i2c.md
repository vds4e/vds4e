# I2C: `/dev/i2c-N`

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

See [device-node permissions](spi.md#device-node-permissions) for who can open
the node. With the packaged service, join the `vds4e` group. The supported ioctls and error codes are listed in the
[I2C adapter reference](../../adapters/i2c-cuse/README.md).

## Create `/dev/i2c-N`

Start VDS4E with `./run.sh`, then in **Adapters** create I2C bus `0`, attach
`generic-i2c-register` at slave address `80` (`0x50`), and load the adapter:

```shell
$ stat -c '%F %n' /dev/i2c-0
character special file /dev/i2c-0
```

One bus can carry several devices at distinct addresses. Unload the adapter
before changing its bindings.

## Use the standard tools

```shell
i2cdetect -y 0                        # 0x50 answers
i2cget -y 0 0x50 0x00 b               # 0x42
i2cset -y 0 0x50 0x01 0x7f b
i2cget -y 0 0x50 0x01 b               # 0x7f
i2ctransfer -y 0 w1@0x50 0x00 r4      # 0x42 0x7f 0x01 0xa5
```

A write message sets the register pointer from its first bytes and writes the
rest; a read returns bytes from the pointer. With `auto_increment` the pointer
advances after each byte. In a C application the same combined transfer is one
`I2C_RDWR` ioctl with two messages; see
[`examples/atmel-at24c256-embedded`](../../examples/atmel-at24c256-embedded/at24c256_tool.c).

For EEPROM behaviour (two-byte addresses, page writes, ACK polling) bind
[`atmel-at24c256`](../../device-models/examples/atmel-at24c256/README.md)
instead.

## Faults

Models run by `generic-i2c-register` can declare `faults:`. They are not
available on `at24c-eeprom`.

```yaml
faults:
  - id: status_read_error
    enabled: false
    target: { command: i2c_read, register: STATUS }
    trigger: { first_n: 1 }
    action: { type: return_error, code: bus_error, message: simulated bus error }
```

A fault is evaluated once for every register byte transferred, so an
`i2ctransfer` that reads four bytes is four `i2c_read` evaluations.

| Field | I2C rule |
| --- | --- |
| `target.command` | `i2c_read` or `i2c_write` |
| `target.register` | register name; required by `force_register_value` and `stuck_at` |
| `target.state` | rejected |

| Action | Effect |
| --- | --- |
| `return_error` | aborts the transfer with `fault_return_error` |
| `timeout` | aborts the transfer with `fault_timeout` |
| `drop` | aborts the transfer with `fault_dropped` |
| `corrupt_response` | XORs the returned byte with `xor_mask`; requires `command: i2c_read` |
| `force_register_value` | sets the register before the access proceeds |
| `stuck_at` | holds the register, or its `mask` bits, at the value until device reset; `persistent: true` keeps it across resets |
| `delay` | rejected |

Model loading fails when a rule in these tables is broken. An aborted transfer
is not rolled back: bytes processed before the faulting one stay written, and
read-clear bits already read stay cleared. A Linux application sees `EIO` for
all three abort actions; the error codes are visible in events and scenario
results.

Enable a fault with `POST /api/v1/faults/{id}/enable` (see the
[API](api.md#faults)) or the `enable_fault`
[scenario action](../development/scenario-format.md#faults-and-time).

A state action does not change a register held by `stuck_at`.

## Behavior

A [behavior flow](../device-models/device-behavior-flow-reference.md#supported-runtimes)
can change registers on `generic-i2c-register` devices, over time or when an
application writes a register. For the second case, name an event in
`model/device.yaml`:

```yaml
- { name: ctrl_meas, address: 0xF4, width_bits: 8, reset_value: 0, access: rw, write_event: measure }
```

and use it as the trigger of a transition in the flow:

```yaml
- id: start
  kind: device_behavior.transition
  source: state-sleep
  sourceHandle: out
  target: state-measuring
  targetHandle: in
  data: { trigger_type: command, trigger: measure, priority: 0, guard_enabled: true, guard_register: ctrl_meas, guard_equals: "0x01", guard_mask: "0x03" }
  ui: {}
```

- Every accepted write sends the event, also when the value does not change. The
  guard sees the new value.
- If no transition accepts the event, the write succeeds and nothing else happens.
  The server therefore does not report a misspelled event name; the behavior
  editor warns about a trigger name that no register declares.
- Reads, state actions and register changes through the control API send no event.
- The register must be writable by the application.

The [BME280 package](../../device-models/examples/bosch-bme280/docs/README.md#forced-mode)
uses this for forced measurements.

## Scenarios

The `send_i2c` scenario action runs the same kind of transfer without an adapter;
see the [scenario format](../development/scenario-format.md#bus-transfers).
