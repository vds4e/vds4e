# Control-plane API and event stream

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

VDS4E exposes a REST control plane under `/api/v1` and a WebSocket event
stream at `/api/v1/events`.

The control plane is for configuration, inspection and observability. Normal
SPI/I²C/GPIO/UART traffic does **not** use REST; Linux host adapters forward
hardware transactions over the framed Protobuf Unix-socket data plane.

The default development base URL is:

```text
http://127.0.0.1:8080/api/v1
```

## Trust boundary

The server binds to loopback by default and the current control API does not
provide an authentication layer. Do not expose it directly to an untrusted
network. If remote access is required, place it behind access control appropriate
for the environment.

The server refuses requests that other websites send through a browser. Programs
such as `curl`, which send no `Origin` header, are not affected. A refused request
answers `403` with one of these codes:

| Code | Reason |
| --- | --- |
| `host_not_allowed` | the `Host` header is not `localhost`, an IP address or an allowed name |
| `origin_not_allowed` | the `Origin` header does not match `Host` and is not allowed |
| `cross_site_request` | the browser marks the request as sent by another website |

To use a DNS name or an HTTPS proxy, list it in `VDS4E_ALLOWED_ORIGINS`; see the
[security policy](../../SECURITY.md#security-notes).

## Endpoint map

### Runtime and health

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/health` | server health plus host CPU/memory/disk/network metrics |
| GET | `/clock` | current simulator virtual time |

`status` is `ok` whenever the server answers. `event_store` reports the
[event history](#websocket-events) on disk:

```json
{
  "status": "ok",
  "system": { "...": "..." },
  "event_store": {
    "enabled": true,
    "degraded": false,
    "dropped_events": 0,
    "failed_batches": 0
  }
}
```

`dropped_events` counts events that were not written, because the disk was too
slow or a write failed, and `failed_batches` counts failed write and cleanup
operations. Both start at zero with the server. `degraded` is `true` when either
is above zero. Dropped events were still sent to connected clients, but are
missing after a restart. Register reads left out by `register_read_sample_rate`
are not counted. With the event store disabled, `enabled` is `false` and the
counters stay at zero.

### Devices and models

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/devices` | list runtime device instances |
| POST | `/devices` | create a runtime instance from a loaded device template |
| GET | `/devices/{id}` | inspect one runtime device |
| GET | `/device-models` | list loaded device templates |
| GET | `/devices/{id}/commands` | list declared commands for the device model |
| GET | `/devices/{id}/flow` | return the behavior flow the device runs, when present; `metadata.applied` marks an applied one |
| PUT | `/devices/{id}/flow` | validate a behavior flow, store it and restart the device with it |
| DELETE | `/devices/{id}/flow` | drop the applied flow and restart the device with its packaged one |
| GET | `/devices/{id}/registers` | list register metadata and current values |
| POST | `/devices/{id}/registers/{address}` | write a register through the control plane |
| GET | `/devices/{id}/state` | inspect current state-machine state |
| POST | `/devices/{id}/reset` | reset the device |

Create an additional instance from a loaded template:

```shell
curl -sS -X POST http://127.0.0.1:8080/api/v1/devices \
  -H 'content-type: application/json' \
  -d '{
    "template_id": "generic-i2c-register",
    "device_id": "i2c-register-2"
  }' | jq
```

A device is returned as:

```json
{
  "id": "i2c-register-2",
  "name": "Generic I2C Register Device",
  "model": "generic-i2c-register",
  "package_id": "generic-i2c-register",
  "bus": "i2c",
  "state": null,
  "image_url": null
}
```

`name` and `model` come from the device model, and `package_id` is the device
package the instance was created from. `state` is `null` for a device without a
state machine, and `image_url` is `null` for a package without an image.

Runtime device IDs must be 1-64 ASCII letters, digits, `.`, `_` or `-`,
and must start with a letter or digit.

Read registers:

```shell
curl -sS \
  http://127.0.0.1:8080/api/v1/devices/generic-i2c-register/registers | jq
```

A register whose model declares a [`write_event`](i2c.md#behavior) also has a
`write_event` field with the name of the event that an application write sends,
for example `"write_event": "measure"`. Other registers omit the field.

Write register address `1`:

```shell
curl -sS -X POST \
  http://127.0.0.1:8080/api/v1/devices/generic-i2c-register/registers/1 \
  -H 'content-type: application/json' \
  -d '{"value":127}' | jq
```

A control-plane register write publishes the same typed register-write domain
event used by the observability system.

### Device packages

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/device-packages` | list installed device packages |
| GET | `/device-packages/{id}/image` | fetch the first supported package image asset |
| POST | `/device-packages/import` | validate and install a package supplied as base64-encoded files |
| DELETE | `/device-packages/{id}` | uninstall a package from the device store |
| GET | `/registry/packages` | experimental: list the built-in package catalog |
| POST | `/registry/install` | experimental: install a catalog package |

The import body has this shape:

```json
{
  "files": [
    {
      "path": "device-package.yaml",
      "content_base64": "..."
    },
    {
      "path": "model/device.yaml",
      "content_base64": "..."
    }
  ]
}
```

Import rejects unsafe paths, duplicate paths, more than 1024 files and more than
32 MiB of content. It answers `201 Created`, or `409` when the package is already
installed. Package contents remain declarative input; the import route does not
load arbitrary executable extensions.

Uninstall answers `204 No Content`, `404` when the package is not in the device
store, and `409 device_package_in_use` while any runtime device created from the
package exists; the message lists the devices.

Installed packages are available in `GET /device-models` and `POST /devices`
immediately, without a restart. A store entry that cannot be used is still listed
by `GET /device-packages`, with an `error` string.

#### Registry routes (experimental)

The catalog is a fixed list compiled into the server. `GET /registry/packages`
returns entries with `id`, `name`, `version`, `bus`, `description` and an `image`
OCI reference. The install body names one of those references:

```json
{ "image": "ghcr.io/vds4e/vds4e-generic-i2c-register:1.0.0" }
```

Any other reference is rejected with `400 package_reference_invalid`. When a
bundled copy with the same ID and version exists, the server installs it;
otherwise it pulls the reference with `vds-cli`, and reports
`400 package_pull_failed` with a short reason if that fails. The install is
refused with `400 device_package_mismatch` when the downloaded package does not
have the listed ID and version, and with `409 device_package_already_installed`
when the ID is already in the store.

### Host adapters

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/adapters` | list configured host adapters |
| POST | `/adapters` | create an SPI, I²C, GPIO, UART or Ethernet adapter |
| DELETE | `/adapters/{id}` | delete an adapter with its bindings; a loaded one is unloaded first |
| POST | `/adapters/{id}/bindings` | attach a runtime device to an adapter endpoint |
| DELETE | `/adapters/{id}/bindings/{device_id}` | remove a device binding |
| POST | `/adapters/{id}/load` | create/load the Linux-facing endpoint |
| POST | `/adapters/{id}/unload` | stop/unload the endpoint |

The create body is `id`, `name`, `bus_type` (`spi`, `i2c`, `gpio`, `uart`,
`ethernet`) and, except for GPIO, `bus_number`. GPIO requires `line_count`
(1 to 1024). SPI and I²C accept an optional `max_frequency_hz`, which is stored
with the adapter and not passed to the helper. Creation answers `201 Created`.
A binding body is `device_id` and `endpoint` (chip select or I²C address; `0`
for UART and Ethernet, ignored for GPIO). See [host adapters](adapters.md).

Example I²C adapter:

```shell
curl -sS -X POST http://127.0.0.1:8080/api/v1/adapters \
  -H 'content-type: application/json' \
  -d '{
    "id": "i2c90",
    "name": "Tutorial I2C",
    "bus_type": "i2c",
    "bus_number": 90
  }' | jq
```

Bind a device at address `0x48`. The JSON endpoint value is decimal, so
`0x48 == 72`:

```shell
curl -sS -X POST http://127.0.0.1:8080/api/v1/adapters/i2c90/bindings \
  -H 'content-type: application/json' \
  -d '{"device_id":"tutorial-temp-sensor","endpoint":72}' | jq

curl -sS -X POST \
  http://127.0.0.1:8080/api/v1/adapters/i2c90/load | jq
```

Loading CUSE or gpio-sim backed adapters may require operating-system
authorization. UART PTY adapters are unprivileged.

Adapters that were loaded when the server stopped are loaded again at the next
start. The API already answers during that time, so a script must wait until
`GET /adapters` reports `"state": "loaded"` instead of relying on `/health`.
Until its turn comes, such an adapter reports `"state": "unloaded"` with
`"restore_pending": true`. The field is `false` in every other case, also while
the adapter is loading. Unloading a waiting adapter cancels its restore.

When the helper process of an adapter ends unexpectedly, the adapter reports
`"state": "error"` with the reason in `error`. Load it again or unload it.

### Scenarios and runs

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/scenarios` | list configured scenarios |
| GET | `/scenarios/{id}` | retrieve a scenario document |
| POST | `/scenarios/{id}/run` | start an asynchronous scenario run |
| GET | `/runs/{run_id}` | inspect run status |
| POST | `/runs/{run_id}/cancel` | request cancellation |
| GET | `/runs/{run_id}/result` | retrieve the finished JSON result |
| GET | `/runs/{run_id}/result/junit` | retrieve the finished result as JUnit XML |

A run starts with HTTP `202 Accepted`. Run status is one of:

```text
queued
running
passed
failed
cancelled
timed_out
```

Start a configured scenario:

```shell
curl -sS -X POST \
  'http://127.0.0.1:8080/api/v1/scenarios/mt25ql256-read-jedec-id/run?revision=1' | jq
```

The run endpoint can also accept a scenario JSON document in the request body
(see the [scenario format](../development/scenario-format.md)). When a body is
supplied, its scenario ID must match the path ID. A run uses its own device
instances and virtual clock; it does not change the live devices.

### Faults

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/faults` | list runtime fault definitions |
| POST | `/faults/{id}/enable` | enable one fault |
| POST | `/faults/{id}/disable` | disable one fault |

Enable/disable succeeds with HTTP `204 No Content`. A fault ID that matches no
device is `404`. When several devices have the fault, select one with
`?device_id=`; without it the answer is `409` and nothing changes.

`GET /faults` returns `id`, `device_id`, `enabled`, `priority`, `persistent`,
`trigger` and `action` for every fault of every runtime device.

### Topology

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/topology` | attached [board topology](topology.md#inspecting-connections) and connection levels |

### Telemetry

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/telemetry/buses` | 60-second transaction-derived telemetry per runtime device |

Telemetry includes transaction count, in-flight operations, throughput,
wall/virtual latency summaries, error rate and health classification. It is
derived observability data, not authoritative device state.

## Error contract

REST errors use a stable JSON envelope:

```json
{
  "code": "device_not_found",
  "message": "device 'missing' was not found"
}
```

Use `code` for programmatic handling. `message` is intended for diagnosis
and UI display.

Depending on the operation, common status classes include:

- `400 Bad Request`: invalid model/request/value or unsupported adapter bus;
- `403 Forbidden`: adapter operation requires authorization;
- `500 Internal Server Error`: adapter process, persistence or package storage
  failure;
- `404 Not Found`: device, package, scenario, run, register or adapter missing;
- `409 Conflict`: duplicate IDs, ambiguous faults or invalid lifecycle state;
- `503 Service Unavailable`: required adapter driver unavailable.

## WebSocket events

Connect to:

```text
ws://127.0.0.1:8080/api/v1/events
```

To replay retained events newer than a known event ID:

```text
ws://127.0.0.1:8080/api/v1/events?after_event_id=1234
```

The server sends JSON arrays containing up to 256 domain events, batching for
up to roughly 20 ms. Each event contains:

- `event_id`: increasing event ID; it starts at 1 again with the server when the
  event store is disabled (see [Event ID restarts](#event-id-restarts));
- `event_type`;
- `timestamp_virtual_ns`;
- `timestamp_wall_ns`;
- optional `device_id`;
- optional `scenario_run_id`;
- typed `payload`.

Current event types are:

```text
transaction_started
transaction_completed
register_read
register_write
state_transition
operation_started
operation_completed
fault_triggered
scenario_started
scenario_step_started
scenario_step_completed
scenario_completed
device_reset
signal_changed
```

Outside `/api`, the server serves the built Web UI when it finds one.

Example client flow:

```text
connect with after_event_id = last committed event
             ↓
receive replayed retained events
             ↓
continue receiving live batches
             ↓
persist/remember newest successfully processed event_id
```

If the requested cursor is older than the retained replay window, the server
first sends a resynchronization notice:

```json
{
  "resync_required": {
    "after_event_id": 100,
    "resume_event_id": 450
  }
}
```

The next messages resume from the oldest event still available. Clients that
need a complete current view should refresh relevant REST snapshots after a
resync notice.

### Event ID restarts

Event IDs restart when the server restarts with the event store disabled, or
when the store file was deleted or replaced. To notice this, name the stream
that the cursor belongs to. A new client sends an empty `stream_id`:

```text
ws://127.0.0.1:8080/api/v1/events?stream_id=
```

The first message is then the ID of the current stream, an opaque string:

```json
{ "event_stream": { "stream_id": "9f2c51d07ab3e846" } }
```

Remember it and send it with the cursor on every reconnect:

```text
ws://127.0.0.1:8080/api/v1/events?after_event_id=1234&stream_id=9f2c51d07ab3e846
```

If the stream is still the same, the connection starts with the same message.
Otherwise it starts with a resynchronization notice that contains the new
`stream_id`, and continues with the oldest event still available:

```json
{
  "resync_required": {
    "after_event_id": 1234,
    "resume_event_id": 1,
    "stream_id": "03be77c1f5a2904d"
  }
}
```

A `stream_id` in the notice always means that the IDs have restarted, even if
`resume_event_id` is above `after_event_id`. The client must drop its cursor and
the IDs it remembers, and store the new `stream_id` together with
`resume_event_id - 1` as its cursor. A cursor above 0 with an empty `stream_id`
gets this notice too, because the server cannot tell where the cursor is from.

The stream ID is kept in the event store and survives a normal server restart.
It also changes when the server did not stop cleanly, because the newest events
may be missing from the store and their IDs are then used again. A store that is
replaced by an older copy of itself keeps its stream ID; the server cannot
notice that.

Without the `stream_id` parameter, the server sends neither the stream message
nor the additional field. It then reports a restart only when the cursor is newer
than its newest event: `resume_event_id` is not greater than `after_event_id`. A
restart goes unnoticed once the new IDs have reached the cursor.

The socket responds to WebSocket Ping frames with Pong. Other incoming payloads
are ignored; the stream is server-to-client observability, not a transaction
transport.

## API stability

VDS4E is pre-1.0. The `/api/v1` prefix identifies the current control-plane
contract, but incompatible changes can still occur before a stable release.
Keep API changes synchronized with this document, Web client types and server
tests.
