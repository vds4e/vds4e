# 0021: Expose VDS4E control plane and authoring workflows through MCP

- Status: Accepted
- Date: 2026-12-29

## Context

VDS4E exposes a REST control plane (`/api/v1`), a WebSocket event stream
(`/api/v1/events`), and a CLI (`vds-cli`) for managing virtual devices,
registers, faults, host adapters, scenarios, and hardware imports (DTS and
CMSIS-SVD).

Embedded developers increasingly use AI coding agents (Claude Code, Cursor,
VS Code, Antigravity, etc.) to write drivers, debug SPI/I2C/GPIO/UART
transactions, inject faults, and author device packages from datasheets.
Today, an agent must shell out to `curl` or `vds-cli`, parse unstructured
output, and manually track WebSocket events. Competitors in the virtual
hardware space are already shipping native Model Context Protocol (MCP)
surfaces as a primary developer workflow.

VDS4E needs a first-class MCP interface that:

- works with both a running `vds-server` and offline/headless authoring
  workflows (`vds-cli` package validation, headless scenarios, DTS/SVD import);
- preserves VDS4E's strict separation between declarative device models,
  control plane, and Linux ABI host adapters;
- remains safe by default (loopback-only, explicit opt-in for privileged host
  adapter loading, bounded context payloads);
- is packaged cleanly so it can be published to the Official MCP Registry and
  community MCP directories.

## Decision

1. **Introduce a dedicated Rust crate `crates/vds-mcp` and expose it through
   `vds-cli mcp` (and a thin `vds-mcp` binary alias).**
   - `crates/vds-mcp` implements the MCP JSON-RPC 2.0 protocol (tools,
     resources, and prompts) with zero `unsafe` code, matching the workspace
     lint policy.
   - `vds-cli mcp` starts a **stdio** MCP server by default, which is the
     universal local transport supported by every desktop/IDE agent host.
   - In a subsequent phase, `vds-server` may mount the same `vds-mcp` core on a
     **Streamable HTTP** endpoint (`/mcp`) for remote, container, and CI agent
     clients, reusing the existing `VDS4E_ALLOWED_ORIGINS` and loopback trust
     boundary.

2. **Two execution modes behind one server:**
   - **Live control-plane mode** (default when `--server-url` is reachable,
     defaulting to `http://127.0.0.1:8080`): calls the existing `/api/v1` REST
     API and maintains a bounded in-memory ring buffer subscribed to
     `/api/v1/events` (using `stream_id` and `after_event_id`) so agents can
     query recent bus transactions, state transitions, and faults without
     holding a WebSocket open themselves.
   - **Offline / headless mode** (always available, even without a running
     `vds-server`): delegates directly to `vds-device-model`, `vds-importer`,
     and `vds-scenario` for schema validation, DTS/SVD package drafting,
     headless scenario execution, and `doctor` diagnostics.

3. **Declarative and non-invasive boundary.**
   - MCP tools must never execute arbitrary shell commands, compile target code,
     or bypass device-package schema validation.
   - Device-model authoring tools produce schema-validated declarative YAML
     packages and run load-checks before reporting success.
   - All tools declare MCP annotations (`readOnlyHint`, `destructiveHint`,
     `idempotentHint`) and return structured JSON alongside concise summaries.

4. **Safety and privilege controls.**
   - A `--read-only` flag disables all state-mutating tools (register writes,
     fault toggles, device creation, adapter load/unload, flow application).
   - Privileged host adapter loading (`adapter_load` for CUSE SPI/I2C,
     `gpio-sim`, Ethernet TAP) is disabled by default unless
     `--allow-privileged-adapters` is passed, preventing an agent from
     unexpectedly triggering host `sudo`/`pkexec` prompts or modifying `/dev`.
   - Event and transaction queries enforce strict limits (default 50, max 500
     items) to avoid exhausting agent context windows.

5. **Registry-ready distribution metadata.**
   - Maintain a root `server.json` manifest conforming to the Official MCP
     Registry schema (`io.github.vds4e/vds4e` or `dev.vds4e/vds4e`), published
     automatically from release tags alongside the `.deb` package, an OCI
     container image (`ghcr.io/vds4e/vds4e-mcp`), and an optional thin npm
     launcher (`@vds4e/mcp-server`) for zero-friction `npx` installation.

## Alternatives

- **Write the MCP server in TypeScript/Python outside the Rust workspace.**
  Rejected as the core implementation: it would duplicate schema validation,
  scenario execution, and importer logic, and drift from `vds-server` types. A
  thin npm wrapper that launches the Rust binary (or talks to `vds-server`)
  gives `npx` ergonomics without splitting the core logic.
- **Embed MCP only inside `vds-server` (HTTP-only).**
  Rejected for Phase 1: many MCP hosts require `stdio` locally, and agents
  frequently need offline authoring (`validate`, `import dts/svd`, headless
  scenarios) when `vds-server` is not running.
- **Wrap `vds-cli` as a shell subprocess.**
  Rejected: brittle stdout parsing, poor error codes, no persistent WebSocket
  event ring buffer, and unnecessary process startup overhead per tool call.

## Consequences

- **Positive:**
  - AI coding agents can inspect live virtual hardware, inject faults, run
    scenarios, and draft/validate device packages natively with structured
    errors (`code` + `message` from the `/api/v1` error contract).
  - Reuses existing `vds-server` endpoints and Rust crates; no changes to the
    Protobuf Unix-socket data plane or Linux ABI adapters are required.
  - Positions VDS4E in the Official MCP Registry and major MCP directories
    (Glama, Smithery, PulseMCP, Awesome MCP Servers) as an Embedded Linux
    virtual peripheral simulator.
- **Negative:**
  - Adds a new crate (`crates/vds-mcp`) and MCP protocol dependency/maintenance
    surface to the Rust workspace.
  - Requires keeping MCP tool schemas synchronized with `/api/v1` changes while
    VDS4E is pre-1.0.

## Migration impact

None for existing users, adapters, or device packages. `vds-cli mcp` is purely
additive. Existing `.deb` packaging will include the `vds-mcp` command/binary
in the next release after implementation.
