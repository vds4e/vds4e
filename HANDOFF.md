# VDS4E Engineering Handoff

Persistent session state for fast resumption without re-scanning the repository.
Update this file at the end of every wave or sprint.

## Current state (after v0.2.0)

- v0.2.0 is released: the Debian package is published. All six repositories carry unpushed Sprint 2 stabilization work.
- `main` at `d51d29d` is red for two reasons, both fixed locally: Clippy (`push_device_package` over 100 lines) and, hidden behind it, `apps/vds-server/tests/publication.rs`, which still required the release workflow to publish packages.
- `../adapters` and `../devices` are mirrors; `tools/sync_mirrors.py` updates them and `--check` compares them and the registry catalog.
- The website's `/install.sh` redirects to `scripts/install.sh` on `main`. Release pruning keeps package files only for the latest version.

## Open blockers

1. **GHCR:** the last publication run failed with HTTP 403 on the first upload, although its token had `packages: write`. Nine of the eleven package names (all but `bosch-bme280` and `generic-gpio-bank`) answer differently from a name that does not exist, so they probably exist as private packages without access for this repository. `VDS_REGISTRY_TOKEN` is not set. An organization owner must act; see [Releases](docs/guides/releases.md#device-packages).
2. **ShellCheck** is not installed locally; only CI runs it.
3. **Not run:** privileged ABI tests. The changed I2C, TAP and unload paths have unit tests only; the UART idle fix was measured on a real PTY.

## Technical debt

- I2C register writes send no behavior events (ADR 0016); a forced measurement (`ctrl_meas`) cannot start a conversion yet.
- Scenario runs ignore applied flows (ADR 0017); the editor cannot run a scenario against an unsaved package change.
- `advance_time` runs a repeating device event at most once per step.
- An adapter helper that crashes after loading stays `Loaded`: `AdapterManager::list` never checks the child.
- `http/adapters.rs` repeats the helper lifecycle for five drivers; extract one managed helper.
- `/health` does not report dropped event-store writes (`persistence_status`).
- With the event store disabled, event IDs restart with the server and an open page ignores new events until reload.
- `GET /devices` lacks `name`, `model` and the source package that the Web UI type expects.
- Two waveform engines (`BusSignalScope`, `waveformSynthesizer`); the download helper is copied in several pages.
