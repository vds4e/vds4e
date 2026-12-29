# VDS4E Engineering Handoff

Persistent session state for fast resumption without re-scanning the repository.
Update this file at the end of every wave or sprint.

## Current state (after v0.2.0)

- v0.2.0 is released: the Debian package is published. `main` holds unreleased work; see `CHANGELOG.md`.
- `../adapters` and `../devices` are mirrors; `tools/sync_mirrors.py` updates them and `--check` compares them and the registry catalog.
- The website's `/install.sh` redirects to `scripts/install.sh` on `main`. Release pruning keeps package files only for the latest version.

## Open blockers

1. **GHCR:** the last publication run failed with HTTP 403 on the first upload, although its token had `packages: write`. Nine of the eleven package names (all but `bosch-bme280` and `generic-gpio-bank`) answer differently from a name that does not exist, so they probably exist as private packages without access for this repository. `VDS_REGISTRY_TOKEN` is not set. An organization owner must act; see [Releases](docs/guides/releases.md#device-packages).
2. **Privileged runs are missing.** Unit tests and fake device trees cover these changes, a real host does not:
   - a member of the `vds4e` group opens the SPI, I2C, GPIO and UART devices of the packaged service without `sudo`;
   - node ownership with `run.sh`, with both `sudo` and `pkexec`;
   - `gpio-sim` recovery after `kill -9` of the helper, and a normal unload;
   - GPIO and TAP after a quick server restart;
   - the BME280 examples in forced mode on a real `/dev/i2c-N`.

## Technical debt

- Scenario runs ignore applied flows (ADR 0017); the editor cannot run a scenario against an unsaved package change.
- A fault that rejects a transfer creates a `fault_triggered` event on the live server but not in a scenario, so `wait_for_event: fault_triggered` never matches it there.
- The Configuration tab in `DevicesPage.tsx` prints the raw adapter state, so an adapter that waits for its restore reads `unloaded` there; `adapterStateLabel` in `features/adapters/adapterModel.ts` gives the right text.
- The resync banner in `layouts/AppShell.tsx` says the stream "fell behind the server buffer", which is wrong after a server restart.
- With the event store disabled, event IDs restart with the server. A client that reconnects after the new IDs have reached its old cursor cannot notice this and misses the events in between; a per-run ID in the protocol would close the gap.
- Two waveform engines (`BusSignalScope`, `waveformSynthesizer`).
- `device-package new` creates CAN, USB and custom packages that no runtime can load; it only warns.
