# @vds4e/mcp-server

Thin Node.js launcher for the [VDS4E](https://vds4e.dev) Model Context Protocol
(MCP) server. It launches your local `vds-mcp` binary (or `vds-cli mcp`) over
`stdio` so AI coding agents can inspect and control virtual SPI, I²C, GPIO,
UART, and Ethernet peripherals on Linux.

## Quick start

```shell
npx -y @vds4e/mcp-server
```

## Prerequisites

Install VDS4E so `vds-mcp` or `vds-cli` is available on `PATH`:

```shell
curl -fsSL https://vds4e.dev/install.sh | bash
```

Or point to a custom binary with `VDS4E_MCP_BIN=/path/to/vds-mcp`. If you prefer
containers, run `ghcr.io/vds4e/vds4e-mcp`:

```shell
docker run -i --rm --network=host ghcr.io/vds4e/vds4e-mcp
```

## Security flags

- `--server-url <URL>` — control-plane URL (default: `$VDS4E_SERVER_URL` or `http://127.0.0.1:8080`)
- `--read-only` — disables all state-mutating tools
- `--allow-privileged-adapters` — enables loading SPI, I²C, GPIO, and Ethernet adapters (UART PTY is always allowed)
- `--event-buffer <N>` — in-memory WebSocket event ring buffer capacity (default: `2000`)

Full documentation: <https://github.com/vds4e/vds4e/blob/main/docs/guides/mcp.md>
