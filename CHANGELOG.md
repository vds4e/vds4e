# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- The Debian package installs a desktop tray icon that starts at login, shows
  the system service status, and offers start, stop, restart, and quit controls.
  Administrators can authorize a desktop account once for these service controls.
- Transactions can be filtered by hexadecimal bytes. The bytes must follow each
  other within TX or within RX; the JSON export contains only the matches.

- Behavior flows run on generic I2C register devices, so a sensor register can
  change over time.
- **Apply to device** in the behavior editor runs an edited flow without a server
  restart (`PUT /api/v1/devices/{id}/flow`); **Restore packaged** undoes it.
- `vds-server --control-address` and `VDS_CONTROL_PORT` for `run.sh` and `dev.sh`
  choose another control port.
- A Timer, Delay, Timeout or Interval node can start a state: State → Timer →
  State.
- The flow editor says why a connection was refused, for example from a NOT to a
  State.

### Changed
- Scheduled device events run at their deadline without a topology, and appear in
  the event stream.
- A behavior flow on a device runtime that cannot run it is a load error.
- A behavior flow with a timing node of zero duration is a load error.
- Web UI pages use the full width; panels are separated by a line instead of
  differing gaps.
- An occupied control port is reported with the address and the option to change
  it. The systemd service no longer restarts in a loop in that case.
- `GET /api/v1/runs/{run_id}/result` and `/result/junit` answer
  `run_without_result` with the reason when a run ended without a result.
  `run_not_complete` now only means that the run is still going.
- A cancelled scenario run reports the result `skipped` instead of `passed`.
- `vds-cli device-package list` no longer falls back to the token owner's
  packages, and `package install` says when it could not register a package in
  the server configuration.

### Fixed
- The behavior editor lists the errors found with the device's registers under
  Problems, not only their number.
- The behavior editor's Test view marked every successful state transition as
  failed.
- Loading an I2C adapter is refused when `/dev/i2c-N` already exists, so it can
  no longer take over a host bus or report a foreign node as its own.
- An adapter whose helper could not be stopped stays loaded and can be unloaded
  again, instead of being reported as unloaded.
- Ethernet TAP start failures show the helper's message instead of always
  asking for privileges.
- The UART adapter no longer uses a full CPU core after an application closes
  the PTY.
- A rejected SPI wire configuration no longer counts as a transaction in flight.
- A client that resumes the event stream before the retained events receives the
  documented resynchronization notice.
- The Web UI showed version 0.1.2 in the 0.2.0 package.
- A refused package upload names the missing registry write access.
- Web UI: an unattached SPI device is no longer shown as assigned; a failed
  reassignment restores the previous one; failed local saves keep the document
  unsaved; blocked UART and Ethernet adapters, unreadable snapshots, a lost event
  stream and failed copies are reported; signal scopes and waveform exports are
  marked as synthesized.

## [0.2.0] - 2026-12-28

### Added
- `scripts/install.sh` installs or upgrades a published Debian package with one
  command, after verifying its checksum and metadata.
- `vds-cli doctor [--json] [--config PATH]` checks the host prerequisites of
  each bus without changing the system, and prints a fix for each gap.
- Bosch BME280 I2C sensor package with fixed calibration and measurement data,
  three faults and six scenarios, and a C example application that reads it
  through `i2c-dev`.
- Scenario action `send_i2c` runs an atomic list of I2C write and read messages.
  It is available in scenario files and in the Visual Scenario Editor, and
  counts towards register and fault coverage (ADR 0014).
- `tests/e2e/drdy/devices.sh` checks the bundled device models through the real
  Linux interfaces with distribution tools and the example applications.
- Fault injection for `generic-i2c-register` devices: errors, timeouts, dropped
  transfers, corrupted reads, and forced or stuck register values.
- The Overview shows a dismissible *First run* checklist with the state of the
  server, devices, adapters and first transaction, and a matching example
  command.
- Experimental: `vds-cli package` packs, pushes, pulls and installs device
  packages as OCI artifacts, and the Device Library can install catalog
  packages (ADR 0015). No packages have been published yet.
- Ethernet TAP adapter with Protobuf frame transport, a declarative ARP/IPv4
  ICMP Echo host runtime, a bundled example package and adapter UI support.
- `GET /api/v1/topology` lists the attached board topology's signal connections
  with their delay, last sampled source level and in-flight delayed deliveries.
- The Web UI shows *Signal connections* on the Overview and, scoped to the
  device, on the Devices Configuration tab.
- Scenario coverage (ADR 0013): run results report, per device the scenario
  touches, which declared commands, registers, states, state transitions and
  faults were exercised. Shown in the JSON result, as `vds4e.coverage.*` JUnit
  properties, as a CLI summary on standard error, in the Visual Scenario
  Editor's result panel and on the Overview's *Scenario run* panel.
- `vds-cli import dts SOURCE --output DIR` drafts a loadable device package per
  enabled SPI, I2C and GPIO Device Tree peripheral and writes a `board.md` summary
  with endpoints, interrupts, skipped nodes and the `device_packages` entries.
  Interrupts routed to a board GPIO controller become a GPIO bank draft and a
  `topology.yaml` that wires the peripheral's `irq` output to that line.

### Changed
- The Web UI Overview shows the live device path from the application under
  test through each adapter (Linux device node) to its virtual device, with
  per-link traffic, the running scenario's step progress, an Attention list
  that includes missing kernel modules with a copyable fix, recent
  transactions with decoded operation names, and a per-bus activity timeline.
- A global top bar shows server state, loaded adapters, virtual time,
  transaction rate, session failures and p95 latency on every page.
- Transactions accepts `?bus=` and `?result=failed` deep links and has a
  "Failures only" filter.
- Web UI visual system: navy surfaces, a larger type scale and sentence-case
  headings instead of uppercase labels.

### Fixed
- The Debian package contains `bme280_read`, and depends on `libgpiod2`, which
  `gpio_tool` needs.
- Starting from a source checkout no longer fails, or overwrites your files,
  when the device store holds an installed or edited copy of an example.
- Imported packages are usable as device templates without a restart, and can
  be uninstalled in the Device Library. One broken store entry no longer hides
  the others.
- The `.deb.sha256` file records only the package file name, so
  `sha256sum --check` works in the download directory.
- The Overview no longer reports host prerequisites as available when no adapter
  is configured.
- The Device Tree importer no longer drops the second of two identical parts
  on different buses; the second gets a bus-prefixed ID.

## [0.1.2] - 2026-10-07

### Changed
- Web UI redesigned as an engineering workstation: one navigation rail and a
  bottom status bar replace the double navigation, placeholder account chrome and
  footer; a token-based design system (dark and light) replaces the glass styling.
- The Web UI home page is now an Overview of Linux device nodes → adapters →
  devices with live bus counters, a derived problems list, recent bus traffic,
  the last scenario run, signal activity, host telemetry and an event tail.
- Transactions and the Logic Analyzer share one capture toolbar; Transactions
  supports `?transaction=` deep links and shows scenario-injected traffic.
- Devices is a three-pane register/command/fault workbench; Adapters shows
  daemon PIDs, kernel-module hints and conflict checks; the Event Log follows the
  tail only while scrolled to the bottom.
- The unused `react-circular-progressbar` Web UI dependency was removed.

## [0.1.1] - 2026-10-07

### Added
- The packaged server serves the bundled React Web UI from the same control-plane
  address, including SPA route fallback.
- The Debian package installs a `vds4e` launcher and a `vds4e.service` systemd
  unit. The service is installed but is not enabled automatically.

### Fixed
- Debian installs no longer leave Web UI assets unused under
  `/usr/share/vds4e/web`; opening `http://127.0.0.1:8080/` now loads the UI.
- Release smoke testing starts the installed server and verifies both the REST
  health endpoint and Web UI routes.

## [0.1.0] - 2026-10-06

### Added
- Debian `amd64` package builder and tag-driven GitHub Release workflow that
  publishes the `.deb` and SHA-256 checksum.
- `signal_changed` domain event for every signal propagation step, shown in the Web
  UI event stream and filters (ADR 0012).
- `i2c-sensor-drdy` example and an I2C + GPIO real-ABI E2E test (i2c-tools, gpiomon).
- On-demand `Device ABI E2E` workflow (QEMU on hosted runners, or a self-hosted
  privileged runner).
- `tests/e2e/drdy`: real-ABI end-to-end test (spidev_test, gpio-sim, gpiomon) for
  the signal topology flow, with a QEMU runner.
- Public device signal ports, `signal_bindings`, and a `topology.yaml` that
  connects them to GPIO lines with deterministic zero-delay or `delay_ns`
  propagation (ADR 0011).
- Register bitfield `read_clear` attribute.
- `spi-sensor-drdy` example package and `config/topology.example.yaml`.
- Optional `topology` key in the server configuration.
- Separate CI jobs for Rust, web UI, native adapters (with ASan/UBSan) and examples.
- CodeQL analysis, Dependabot configuration and a security policy.

### Fixed
- `vds4e-spi-cuse` implements `SPI_IOC_RD_MODE32` and `SPI_IOC_WR_MODE32`, so the
  upstream `spidev_test` works.
- Web UI lint errors in the waveform feature fixed at their source.
- The live-server signal pump now logs the device events it applies and reports a
  persistent failure once.

### Changed
- The live-server timer pump sleeps until the next scheduled deadline and is woken
  by transactions instead of ticking every 2 ms.
- `uart-pty` adapter builds the shared bridge via `add_subdirectory`.
- Workspace `rust-version` aligned with the pinned 1.91.1 toolchain; repository metadata corrected.
