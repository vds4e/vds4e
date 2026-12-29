# VDS4E MCP Server — Design, Roadmap & Directory Rollout Plan

> Companion design plan for [ADR 0021](../adr/0021-expose-vds4e-through-mcp.md).
> Covers the current v0.3.0 surface, future roadmap integration, and publication
> to the Official MCP Registry and community MCP directories.

---

## 1. Goals & Positioning

VDS4E's MCP server turns VDS4E into an **AI-native virtual hardware workbench
for Embedded Linux**:

1. **Close the edit → simulate → inspect loop for coding agents:** an agent
   writing a Linux userspace SPI/I2C/GPIO/UART driver can attach a virtual
   device, run the user's code or a scenario, inspect register bitfields and
   captured bus transactions, inject faults (timeout, NACK, stuck-at register,
   corrupted response), and verify recovery automatically.
2. **Accelerate device-package authoring:** an agent reading a datasheet PDF,
   Device Tree (`.dts`), or CMSIS-SVD (`.svd`) can draft, validate, and
   load-check declarative VDS4E device packages without leaving the editor.
3. **Discoverability:** publish VDS4E to the Official MCP Registry and major
   MCP directories so embedded engineers searching for hardware/IoT/Linux
   simulation tools find VDS4E immediately.

---

## 2. Architecture Overview

```text
┌────────────────────────────────────────────────────────────────────┐
│  AI Host (Claude Code / Cursor / VS Code / Windsurf / Antigravity) │
└───────────────────────────────┬────────────────────────────────────┘
                                │ MCP (JSON-RPC 2.0)
                                │ Phase 1: stdio (`vds-cli mcp` / `vds-mcp`)
                                │ Phase 2: Streamable HTTP (`vds-server /mcp`)
                                ▼
┌────────────────────────────────────────────────────────────────────┐
│                        crates/vds-mcp                              │
│  ┌──────────────────────┐  ┌─────────────────────────────────────┐ │
│  │ Tool / Resource /    │  │ Event Ring Buffer (bounded, e.g.    │ │
│  │ Prompt Router        │  │ 2,000 events, stream_id tracking)   │ │
│  └──────────┬───────────┘  └──────────────────▲──────────────────┘ │
│             │                                 │                    │
│     ┌───────┴────────┐               WebSocket│/api/v1/events      │
│     │                │                        │                    │
│     ▼                ▼                        │                    │
│  Offline Core    REST Client ─────────────────┴───────────────┐    │
│  (vds-importer,  (/api/v1/*)                                  │    │
│   vds-scenario,                                               ▼    │
│   vds-device-model)                                     vds-server │
└────────────────────────────────────────────────────────────────────┘
```

### Key Design Decisions
- **Single Rust core (`crates/vds-mcp`):** Avoids schema/type drift with
  `vds-server`, `vds-device-model`, `vds-importer`, and `vds-scenario`.
- **Graceful degraded mode:** If `vds-server` is not running, offline tools
  (`vds_doctor`, `vds_validate_package`, `vds_import_dts`, `vds_import_svd`,
  `vds_run_headless_scenario`) still work seamlessly; live tools return a
  structured, actionable error (`server_unreachable` + hint to run `vds4e`).
- **Context-window hygiene:** Bus transactions and register maps can be noisy.
  All list/query tools support filtering (`device_id`, `event_type`, `since_id`,
  `limit`) and return compact JSON.

---

## 3. MCP Surface Design (Phased)

### Phase 1 — Current v0.3.0 Capabilities (Immediate Delivery)

Everything in Phase 1 maps 1:1 to existing `/api/v1` endpoints and `vds-cli`
crates—no breaking changes to `vds-server` required.

#### 3.1 Live Inspection Tools (`readOnlyHint: true`)

| Tool Name | Backing Endpoint / Source | Purpose |
| :--- | :--- | :--- |
| `vds_health` | `GET /api/v1/health`, `GET /api/v1/clock` | Server status, virtual clock, event store health |
| `vds_list_devices` | `GET /api/v1/devices`, `GET /api/v1/device-models` | Active runtime devices and loaded templates |
| `vds_get_device` | `GET /api/v1/devices/{id}`, `/commands`, `/state`, `/flow` | Detailed snapshot of one device |
| `vds_get_registers` | `GET /api/v1/devices/{id}/registers` | Register map, bitfields, reset/current values, `write_event` |
| `vds_list_adapters` | `GET /api/v1/adapters` | Host adapters, bindings, Linux endpoints (`/dev/*`), errors |
| `vds_list_faults` | `GET /api/v1/faults` | All declared faults across devices and enabled state |
| `vds_get_topology` | `GET /api/v1/topology` | Cross-device signal connections (e.g. DRDY/IRQ → GPIO) |
| `vds_get_telemetry` | `GET /api/v1/telemetry/buses` | 60s bus throughput, latency, error rate, health |
| `vds_query_events` | WS ring buffer (`/api/v1/events`) | Filter recent transactions, register R/W, state transitions, faults |
| `vds_list_packages` | `GET /api/v1/device-packages` | Installed device packages and any load errors |
| `vds_list_scenarios` | `GET /api/v1/scenarios` | Configured scenarios |

#### 3.2 Live Control Tools (`readOnlyHint: false`, disabled under `--read-only`)

| Tool Name | Backing Endpoint | Safety / Notes |
| :--- | :--- | :--- |
| `vds_create_device` | `POST /api/v1/devices` | Instantiate a device from a loaded template |
| `vds_write_register` | `POST /api/v1/devices/{id}/registers/{address}` | Control-plane register write (for simulating sensor values/states) |
| `vds_reset_device` | `POST /api/v1/devices/{id}/reset` | Reset device registers and state machine |
| `vds_set_fault` | `POST /api/v1/faults/{id}/enable\|disable` | Enable/disable a fault (supports `device_id` disambiguation) |
| `vds_apply_flow` | `PUT/DELETE /api/v1/devices/{id}/flow` | Hot-apply or revert a behavior flow on a running device |
| `vds_adapter_manage` | `POST/DELETE /api/v1/adapters*` | Create, bind, unbind, unload, delete adapters |
| `vds_adapter_load` | `POST /api/v1/adapters/{id}/load` | **Privileged guard:** UART PTY allowed by default; CUSE/gpio-sim/TAP require `--allow-privileged-adapters` |
| `vds_run_scenario` | `POST /api/v1/scenarios/{id}/run` + poll `/runs/{run_id}` | Run a scenario (by ID or inline JSON), optionally wait and return pass/fail + coverage summary |

#### 3.3 Offline / Authoring Tools (Work Without `vds-server`)

| Tool Name | Backing Crate | Purpose |
| :--- | :--- | :--- |
| `vds_doctor` | `vds-cli` doctor logic | Check host prerequisites (CUSE, `gpio-sim`, permissions, kernel modules) |
| `vds_validate_package` | `vds-device-model` | Validate a local device package directory against JSON schemas & load-check |
| `vds_import_dts` | `vds-importer` | Draft device packages + `topology.yaml` from a Linux Device Tree (`.dts`) |
| `vds_import_svd` | `vds-importer` | Draft I2C register device packages from a CMSIS-SVD (`.svd`) file |
| `vds_run_headless_scenario` | `vds-scenario` | Run a YAML scenario file headlessly with virtual clock, returning JSON & coverage |

#### 3.4 MCP Resources & Prompts

- **Resources (read-only context URIs):**
  - `vds://devices` — current runtime device list
  - `vds://devices/{id}/registers` — live register map
  - `vds://adapters` — current host adapters & Linux `/dev/*` paths
  - `vds://topology` — board signal topology
  - `vds://schemas/{name}` — embedded JSON schemas (`device-model`, `device-package`, `scenario`, `topology`) so agents author 100% schema-valid YAML on the first try
- **Prompts (reusable workflows):**
  - `debug-bus-issue` — guides the agent through checking adapter state, querying recent `transaction_*` and `fault_triggered` events, inspecting registers, and identifying protocol mismatches.
  - `author-device-package` — guides the agent to read `vds://schemas/device-model`, draft a package from datasheet/SVD/DTS info, and iterate with `vds_validate_package`.
  - `fault-resilience-test` — guides the agent to list faults, enable a fault (timeout/corrupt/stuck-at), run a scenario or user test, and verify recovery.

---

### Phase 2 — Near-Term Evolution (v0.4.x)

Aligns with [ROADMAP.md](../ROADMAP.md) runtime and registry milestones:

1. **Streamable HTTP MCP endpoint inside `vds-server` (`/mcp`):**
   - Enables Docker, devcontainer, remote workstation, and CI-hosted agents to
     connect directly via URL without spawning a local `stdio` process.
   - Reuses `vds-server`'s `Host`/`Origin` CSRF guard and adds optional bearer
     token auth when bound beyond loopback.
2. **Real-time MCP Resource Subscriptions:**
   - Emit `notifications/resources/updated` when a device state transitions, a
     fault triggers, or an adapter changes state.
3. **OCI Registry Tools:**
   - `vds_registry_search` and `vds_registry_install` once OCI package
     publishing (ADR 0015) is unblocked on GHCR.
4. **Live Virtual Clock & Unsaved-Flow Scenario Execution:**
   - Expose `vds_clock_advance` when live server virtual-time mode lands.
   - Support running scenarios against applied (unsaved) flows once the ADR 0017
     technical debt is resolved.

---

### Phase 3 — Long-Term / Future-Proofing (v0.5+)

Aligns with the VDS4E product opportunity backlog and Bridge One:

1. **AI-Assisted Datasheet-to-Model Pipeline:**
   - Structured MCP tools for incremental register/bitfield/command drafting
     with source provenance (datasheet page/table citations) and automatic
     schema + scenario verification.
2. **Reproducible State & Time-Travel Debugging:**
   - `vds_checkpoint_save`, `vds_checkpoint_restore`, `vds_replay_start` for
     deterministic bug reproduction and shareable bug bundles.
3. **Bridge One (Hardware-in-the-Loop) Integration:**
   - Tools to inspect physical target bus state (`VTREF`, active I2C/SPI/GPIO
     lines), lease virtual peripherals to a real embedded board via Bridge One,
     and reconcile hardware/simulator state.
4. **MCP Apps (Interactive UI Widgets):**
   - Optional rich MCP UI views (embedded register bitfield inspector and
     reconstructed SPI/I2C/UART waveform viewer) for MCP hosts that support
     interactive UI rendering.

---

## 4. Implementation Milestones

| Milestone | Scope | Verification |
| :--- | :--- | :--- |
| **M1: Core & Stdio Skeleton** | Add `crates/vds-mcp`, wire `vds-cli mcp` (`--server-url`, `--read-only`, `--allow-privileged-adapters`), implement MCP handshake, `vds_health`, `vds_doctor`, and `vds://schemas/*`. | Unit tests + JSON-RPC stdio round-trip test. |
| **M2: Full Live + Offline Toolset** | Implement all Phase 1 inspection, control, offline authoring tools, WS event ring buffer (`stream_id` + resync), and Prompts. | Integration tests against an in-process `vds-server` + real MCP client smoke test (Claude Code / Cursor / Antigravity). |
| **M3: Packaging & Thin Launcher** | Ship `vds-mcp` in `.deb` package, build `ghcr.io/vds4e/vds4e-mcp` OCI image, and publish `@vds4e/mcp-server` npm wrapper (downloads/invokes `vds-mcp` or connects to `vds-server`). | Clean-machine install test on Ubuntu 22.04 / 24.04. |
| **M4: Registry & Directory Launch** | Add `server.json`, `glama.json`, GitHub Actions release automation, and submit to all target MCP directories. | `mcp-publisher validate server.json` passes; live listings verified. |

---

## 5. Publishing to MCP Directories ("MCP Sitelerine Ekleme")

Most MCP directories ingest metadata from the **Official MCP Registry** and
GitHub repositories. To maximize discoverability and pass automated ownership
checks, execute in this order:

### Step 1: Repository & Package Prerequisites
1. **Add `server.json` at repository root** (official schema):
   ```json
   {
     "$schema": "https://static.modelcontextprotocol.io/schemas/2025-10-17/server.schema.json",
     "name": "io.github.vds4e/vds4e",
     "title": "VDS4E — Virtual Device Simulator for Embedded Linux",
     "description": "Control virtual SPI, I2C, GPIO, UART and Ethernet peripherals, inspect registers, inject faults, and run headless Embedded Linux test scenarios.",
     "version": "0.4.0",
     "websiteUrl": "https://vds4e.dev",
     "repository": {
       "url": "https://github.com/vds4e/vds4e",
       "source": "github"
     },
     "packages": [
       {
         "registryType": "npm",
         "registryBaseUrl": "https://registry.npmjs.org",
         "identifier": "@vds4e/mcp-server",
         "version": "0.4.0",
         "transport": { "type": "stdio" }
       },
       {
         "registryType": "oci",
         "registryBaseUrl": "https://ghcr.io",
         "identifier": "ghcr.io/vds4e/vds4e-mcp",
         "version": "0.4.0",
         "transport": { "type": "stdio" }
       }
     ]
   }
   ```
   *(Note: in `@vds4e/mcp-server/package.json`, set `"mcpName": "io.github.vds4e/vds4e"` so the official registry's package-ownership check succeeds.)*
2. **Add `glama.json` + lightweight `Dockerfile`** (for Glama's automated
   containerized inspection and maintenance/security score).
3. **Add `docs/guides/mcp.md`** with copy-paste configuration snippets for:
   - Claude Code / Claude Desktop
   - Cursor
   - VS Code (GitHub Copilot MCP)
   - Windsurf / Antigravity
   and add a dedicated section or `/mcp` page on `vds4e.dev`.

### Step 2: Target Directories & Submission Order

| Priority | Platform | Submission Method | Notes |
| :---: | :--- | :--- | :--- |
| **1** | **Official MCP Registry** (`registry.modelcontextprotocol.io`) | `mcp-publisher validate server.json` → `mcp-publisher publish` via GitHub Actions OIDC on release tag | Source of truth; many downstream directories auto-sync from here. |
| **2** | **Glama** (`glama.ai/mcp`) | Submit GitHub repo URL + `glama.json` | Generates quality/security/license badges; often required before Awesome-list PRs. |
| **3** | **Awesome MCP Servers** (`punkpeye/awesome-mcp-servers`) | GitHub Pull Request under *Developer Tools* / *Embedded / IoT* | Highest organic GitHub traffic; keep description concise and factual. |
| **4** | **Official MCP Servers Repo** (`modelcontextprotocol/servers`) | PR to community servers list in `README.md` | High-trust reference list. |
| **5** | **PulseMCP** (`pulsemcp.com`) | Web submission / auto-sync from Official Registry | Enriched metadata & category search. |
| **6** | **Smithery** (`smithery.ai`) | Directory submission pointing to GitHub + `server.json` | Still widely searched as a public MCP directory. |
| **7** | **VDS4E Website (`vds4e.dev`)** | Dedicated MCP docs & install snippet | Cross-link from `server.json` (`websiteUrl`) and GitHub README. |

### Step 3: Release Automation
- Add a `.github/workflows/mcp-publish.yml` job triggered on version tags:
  1. Build and attach `vds-mcp` binaries / `.deb` to the GitHub Release.
  2. Push `ghcr.io/vds4e/vds4e-mcp:<version>` (once GHCR org permissions in
     `HANDOFF.md` blocker #1 are resolved).
  3. Publish `@vds4e/mcp-server` to npm (via npm Trusted Publishing / OIDC).
  4. Run `mcp-publisher publish server.json` via GitHub OIDC.
