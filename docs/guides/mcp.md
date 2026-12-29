# Model Context Protocol (MCP) server

[Documentation](../README.md) · [CLI guide](cli.md) · [Control-plane API](api.md) · [ADR 0021](../adr/0021-expose-vds4e-through-mcp.md)

VDS4E ships a built-in **MCP stdio server** (`vds-cli mcp` and standalone
`vds-mcp`) so AI coding agents can inspect and control virtual SPI, I²C, GPIO,
UART, and Ethernet peripherals, query bus transactions, inject faults, run
scenarios, and validate or draft declarative device packages.

## Quick start

Run against a local `vds4e` server (defaults to `http://127.0.0.1:8080`, or set
`VDS4E_SERVER_URL`):

```shell
vds-cli mcp
```

Or run the standalone binary:

```shell
vds-mcp --server-url http://127.0.0.1:8080
```

Or launch via npm (invokes your installed `vds-mcp` or `vds-cli mcp`) or Docker:

```shell
npx -y @vds4e/mcp-server
```

```shell
docker run -i --rm --network=host ghcr.io/vds4e/vds4e-mcp
```

Offline authoring tools (`vds_validate_package`, `vds_run_headless_scenario`,
`vds_import_dts`, `vds_import_svd`) and embedded JSON schema resources
(`vds://schemas/*`) work even when `vds-server` is not running.

## Security flags

| Flag | Default | Effect |
| --- | --- | --- |
| `--server-url <URL>` | `$VDS4E_SERVER_URL` or `http://127.0.0.1:8080` | Control-plane base URL (`http://host:port`) |
| `--read-only` | `false` | Hides and rejects all state-mutating tools |
| `--allow-privileged-adapters` | `false` | Allows `vds_adapter_load` for SPI, I²C, GPIO, and Ethernet (UART PTY is always allowed) |
| `--event-buffer <N>` | `2000` | Maximum events kept in the in-memory WebSocket ring buffer (`1..=100000`) |

All diagnostics and logs are written to `stderr`; `stdout` carries only
newline-delimited JSON-RPC 2.0 messages.

## Client configuration

### Claude Code

```shell
claude mcp add vds4e -- vds-cli mcp
```

For read-only inspection:

```shell
claude mcp add vds4e -- vds-cli mcp --read-only
```

### Claude Desktop (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "vds4e": {
      "command": "vds-cli",
      "args": ["mcp", "--server-url", "http://127.0.0.1:8080"]
    }
  }
}
```

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "vds4e": {
      "command": "vds-cli",
      "args": ["mcp"]
    }
  }
}
```

### VS Code (`.vscode/mcp.json`)

```json
{
  "servers": {
    "vds4e": {
      "type": "stdio",
      "command": "vds-cli",
      "args": ["mcp"]
    }
  }
}
```

### Windsurf / Antigravity

```json
{
  "mcpServers": {
    "vds4e": {
      "command": "vds-cli",
      "args": ["mcp"]
    }
  }
}
```

## Tools

### Live inspection (`readOnlyHint: true`)

- `vds_health` — server health, event store status, host telemetry, virtual clock
- `vds_list_devices` — active runtime devices and loaded model templates
- `vds_get_device` — device metadata, commands, state, and active flow
- `vds_get_registers` — register map, bitfields, values, and `write_event` triggers
- `vds_list_adapters` — host adapters, bindings, `/dev/*` endpoints, error state
- `vds_list_faults` — declared faults and enabled status
- `vds_get_topology` — cross-device signal connections (DRDY/IRQ → GPIO)
- `vds_get_telemetry` — 60-second bus telemetry
- `vds_query_events` — filtered query over the buffered `/api/v1/events` stream (default 50, max 500)
- `vds_list_packages` — installed device packages
- `vds_list_scenarios` — configured scenarios

### Live control (`readOnlyHint: false`, disabled under `--read-only`)

- `vds_create_device` — instantiate a runtime device from a template
- `vds_write_register` — write a register through the control plane
- `vds_reset_device` — reset registers and state machine
- `vds_set_fault` — enable or disable a fault (optional `device_id`)
- `vds_apply_flow` — hot-apply or revert a behavior flow
- `vds_adapter_manage` — create, delete, bind, unbind, or unload an adapter
- `vds_adapter_load` — load an adapter endpoint (UART PTY allowed by default; others require `--allow-privileged-adapters`)
- `vds_run_scenario` — run an isolated scenario (optionally wait and return result)

### Offline authoring (`readOnlyHint: true`)

- `vds_validate_package` — validate manifest, model, flow, and runtime driver
- `vds_run_headless_scenario` — run a YAML scenario with a manual virtual clock and return coverage
- `vds_import_dts` — preview a virtual board draft from a `.dts` file
- `vds_import_svd` — preview drafted I²C register YAML models from a `.svd` file

## Resources

- `vds://devices`
- `vds://adapters`
- `vds://topology`
- `vds://devices/{id}/registers` (template)
- `vds://schemas/device-model`
- `vds://schemas/device-package`
- `vds://schemas/scenario`
- `vds://schemas/server-config`
- `vds://schemas/topology`

## Prompts

- `debug-bus-issue` — step-by-step diagnosis for a virtual peripheral
- `author-device-package` — schema-guided device package creation and validation
- `fault-resilience-test` — inject a fault, run a test, verify recovery, and reset
