---
name: vds4e-review
description: Review VDS4E changes or a subsystem for architecture boundary violations and code defects, and verify each finding before reporting it. Use when asked for a code review, architecture review or a pre-merge check of VDS4E work.
---

# VDS4E: architecture and code review

Authority: [VDS4E_ARCHITECTURE.md](../../../VDS4E_ARCHITECTURE.md) and accepted [ADRs](../../../docs/adr/README.md). Review the diff and whatever it calls; say what was not reviewed.

## Boundaries

| Check | Where to look | Violation |
| --- | --- | --- |
| Adapters carry no device semantics (§3.5) | `adapters/` | opcode, register, device ID or timing rule in adapter code |
| One authoritative runtime (§3.1) | `apps/vds-web`, `adapters/` | behavior or state that the server does not own |
| Control and data plane (§3.2) | `apps/vds-server/src/http/` | a REST or WebSocket path carrying bus transactions |
| Determinism (§3.6) | `crates/` | wall clock, sleeps or unordered iteration affecting a result instead of the simulator clock |
| Package trust (§16) | `crates/vds-core/src/device_package.rs`, `apps/vds-cli/src/package.rs`, `apps/vds-cli/src/oci.rs`, `apps/vds-server/src/http/packages.rs` | path or link escape, overwriting an unmanaged package, unbounded archive or download, executing package content |
| Privilege (§3.7) | server, adapter lifecycle | the server or Web UI needing root or handling a password |
| Contracts (§3.8) | `schemas/`, `crates/vds-protocol/proto/vds.proto` | non-additive change without a stated reason; reused protobuf field number; schema, code, examples, tests and docs not changed together |
| ADR needed (§19, §20) | the diff | new runtime driver, bus, plane or dependency direction without one; an accepted ADR rewritten |

## Code and anti-slop quality

- Linux ABI: errno and ioctl behavior match what real tools expect; frame and length bounds; partial I/O; cleanup on every exit path.
- Server: no blocking work on the transaction path; errors are structured and leak nothing.
- Frontend and state honesty: no `localStorage`-only settings presented as persisted backend configuration; no silently swallowed API errors (`.catch(() => [])`) or ignored WebSocket `resync_required` frames; synthetic waveforms clearly labeled; zero hardcoded colors outside `tokens.css`.
- Duplication and dead code: flag duplicated helpers, dead code, or unnecessary abstractions introduced by a diff.
- Tests: behavior changes have a test that fails without the change. Fake hosts and mocks can hide real-host behavior; name what only a real run would show.
- Docs and `CHANGELOG.md` match; no leaked internal agent/process language in user-facing copy.

## Verify before reporting

1. Read the code on both sides of the suspected path; search for a guard elsewhere.
2. Check that an ADR or the architecture document does not require the behavior.
3. Reproduce with a focused test or command when permitted (privileged ABI tests need a request).
4. Report as **confirmed** (reproduced, or unambiguous from the code) or **plausible** (say what would settle it). Drop the rest.

Each finding: severity, `file:line`, triggering input, expected and actual behavior, rule broken. No style remarks that the formatter or linter already enforces.
