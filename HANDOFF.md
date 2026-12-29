# VDS4E Engineering Handoff

Persistent session state for fast resumption without re-scanning the repository.
Update this file at the end of every wave or sprint.

## Current state (after v0.2.0)

- v0.2.0 is released: the Debian package is published. `main` holds unreleased work; see `CHANGELOG.md`.
- `../adapters` and `../devices` are mirrors; `tools/sync_mirrors.py` updates them and `--check` compares them and the registry catalog.
- The website's `/install.sh` redirects to `scripts/install.sh` on `main`. Release pruning keeps package files only for the latest version.

## Workbench UX changes

- The working tree includes guided device setup, connection retry, grouped navigation, a performance menu and a searchable `/scenarios` page. Overview offers the BME280 identification demo or the Micron JEDEC example when installed.
- The UI changes use existing server endpoints. The setup dialog waits for a running adapter and a concrete Linux endpoint before showing success. A failed start keeps the device and binding for another attempt.
- The parallel changes were reviewed and integrated locally. New and updated test cases are unexecuted. Web checks and browser verification remain pending under the validation cadence in `AGENTS.md`. No UX commit or deployment was requested.

## Open blockers

1. **GHCR:** the last publication run failed with HTTP 403 on the first upload, although its token had `packages: write`. Nine of the eleven package names (all but `bosch-bme280` and `generic-gpio-bank`) answer differently from a name that does not exist, so they probably exist as private packages without access for this repository. `VDS_REGISTRY_TOKEN` is not set. An organization owner must act; see [Releases](docs/guides/releases.md#device-packages).
2. **Privileged runs are missing.** Unit tests and fake device trees cover these changes, a real host does not:
   - the user who installed the package, and a member of the `vds4e` group, open the SPI, I2C, GPIO and UART devices of the packaged service without `sudo`;
   - node ownership with `run.sh`, with both `sudo` and `pkexec`;
   - `gpio-sim` recovery after `kill -9` of the helper, and a normal unload;
   - GPIO and TAP after a quick server restart;
   - the BME280 examples in forced mode on a real `/dev/i2c-N`.

## Technical debt

- Scenario runs ignore applied flows (ADR 0017); the editor cannot run a scenario against an unsaved package change.
- The Configuration tab in `DevicesPage.tsx` prints the raw adapter state, so an adapter that waits for its restore reads `unloaded` there; `adapterStateLabel` in `features/adapters/adapterModel.ts` gives the right text.
- The resync banner in `layouts/AppShell.tsx` says the stream "fell behind the server buffer", which is wrong after a server restart.
- An event store that is replaced by an older copy of itself keeps its `stream_id`, so clients cannot notice that its IDs went back.
- Transaction events carry no I2C address, message boundaries or failing byte, and no SPI wire settings, so `features/waveform/busSignals.ts` takes the address from the binding and assumes the rest.
- `device-package new` creates CAN, USB and custom packages that no runtime can load; it only warns.
