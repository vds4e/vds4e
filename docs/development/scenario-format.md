# Scenario format

[Documentation](../README.md) · [Getting started](../guides/getting-started.md) · [Adapters](../guides/adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](../guides/troubleshooting.md)

A scenario is a YAML or JSON document that drives devices through the runtime on
a virtual clock. The schema is
[`schemas/scenario.schema.json`](../../schemas/scenario.schema.json). Package
scenarios live in the directory named by `spec.validation.scenarios`.

```yaml
schema_version: 1
scenario: { id: register-readback, name: Register write and read back, timeout_ms: 20 }
steps:
  - id: write
    action: send_i2c
    device: generic-i2c-register
    messages: [{ write: "01 7F" }]
    save_as: written
  - id: read
    action: send_i2c
    device: generic-i2c-register
    messages: [{ write: "01" }, { read: 1 }]
    save_as: control
  - id: check
    action: assert_response
    source: control
    expected: "7F"
```

`scenario.id` uses lower-case letters, digits, `_` and `-`. Step IDs and
`save_as` names are unique within a document. Steps run in order; a failing step
skips the rest unless it sets `continue_on_failure: true`.

## Bus transfers

| Action | Fields |
| --- | --- |
| `send_spi` | `device`, `tx` (hex bytes separated by spaces), `save_as` |
| `send_i2c` | `device`, `messages`, `save_as` |

`messages` holds 1 to 42 entries, each either `{ write: "<hex bytes>" }` with the
register address first, or `{ read: <count> }` with a count from 1 to 65535. The
messages are one atomic transfer to the device; no slave address is given. The
saved response is all read bytes concatenated in order, and is empty when there
is no read message.

A rejected or faulted transfer does not fail its step: the error is saved under
`save_as` for `assert_error`. The step still reports the events of the transfer,
including `fault_triggered` for the fault that rejected it.

## Assertions

| Action | Fields |
| --- | --- |
| `assert_response` | `source` (a `save_as` name), `expected` (hex bytes) |
| `assert_error` | `source`, `expected_code` (for example `fault_return_error`) |
| `assert_register` | `device`, `register` (name), `expected` (integer) |
| `assert_state` | `device`, `expected` (state name) |

`assert_register` and `assert_state` inspect the runtime without a bus access.

## Faults and time

| Action | Fields |
| --- | --- |
| `enable_fault`, `disable_fault` | `fault` (ID) |
| `reset_device` | `device` |
| `advance_time` | `duration_ms` |
| `wait_for_event` | `event`, `timeout_ms`, optional `device` |

`event` is one of `device_operation_started`, `device_operation_completed`,
`state_transition`, `fault_triggered` and `fault_delay_completed`.

## Running

```shell
cargo run --locked -p vds-cli -- scenario run path/to/scenario.yaml \
  --config config/vds-server.yaml
```

The devices come from the configured packages. See
[JUnit export](junit-export.md) and [scenario coverage](scenario-coverage.md).
