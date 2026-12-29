# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-29

### Security
- The control API refuses requests that other websites send through the user's
  browser, including the event WebSocket and DNS rebinding. Programs such as
  `curl` are not affected.
- Device package images are served with a Content Security Policy that blocks
  scripts and external content.

### Added
- `GET /health` reports whether the event store lost events (`event_store`).
- `GET /adapters` marks an adapter that still waits for its restore at startup with
  `restore_pending`; `vds-cli adapter list` shows it as `pending`.
- The registers API returns the `write_event` of a register.
- The event stream has a `stream_id`. A client that sends it with its cursor gets
  `resync_required` whenever the event IDs have restarted, also when the new IDs
  have already passed its cursor. The Web UI uses it. Clients that do not send it
  see no change.
- The Web UI shows adapters that still wait to load at startup and can cancel the
  loading. Its problems list reports events that could not be saved to disk.
- The behavior editor suggests the events that I2C registers declare and warns
  about names that no register declares.
- The BME280 package (0.2.0) supports forced mode: a write to `ctrl_meas` starts a
  measurement, `status.measuring` is set for 9.3 ms and the sensor returns to
  sleep mode.
- `vds-cli adapter` lists, creates, deletes, binds, unbinds, loads and unloads host
  adapters of a running server.
- Adapters can be deleted on the Adapters page and with `DELETE /adapters/{id}`.
- `tests/e2e/privileged.py` checks the device access of a root server with one
  command; CI runs it with the built package.
- Each adapter in the list has an **Add device** row that leads to its connect form.
- **Add Device** is a four-step wizard (Model, Configure, Connect, Ready) that also
  creates and starts the adapter and shows the Linux path of the device.
- The Overview page starts with a quick demo, connecting a device or running a test.
- A Scenarios page lists and runs all packaged scenarios.
- `vds-cli import svd` drafts I2C register packages from CMSIS-SVD peripherals. Bit
  fields that cross a byte are split; fields that do not fit their register are
  left out with a warning.
- `--json` for `device-package validate`, `device-package list`, `import dts` and
  `import svd`.
- Help for every `vds-cli` subcommand, and `--option=value` syntax.
- A register of a generic I2C device can declare `write_event`, so an application
  write can start a behavior flow, for example a forced measurement.
- The user who installs the Debian package with `sudo` owns the service's SPI, I2C,
  GPIO and UART devices and can open them without `sudo`. `/etc/default/vds4e`
  stores the user. Members of the new `vds4e` system group can open them too;
  removing or purging the package keeps the group.
- An upgrade of the Debian package restarts a running service.
- `run.sh` stops the packaged service while the workspace runs, shows the Web UI on
  the service's port and starts the service again at the end.
- The devices API returns the name, model and source package of each device.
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
- The Web UI menu is grouped into Workspace and Test & Debug, with Settings and
  Documentation below. Transaction rate and latency are in the Performance menu.
- The behavior editor accepts events sent by I2C register writes. Its Test view
  shows short states and every transition that may have run.
- A behavior flow applied to a BME280 before this version stays active and
  replaces the packaged forced mode; **Restore packaged** switches to it.
- `device-package new` and `validate` warn when the server has no runtime for the
  bus (CAN, USB, custom).
- Opening VDS4E by a DNS name or through an HTTPS proxy needs
  `VDS4E_ALLOWED_ORIGINS`. `localhost` and IP addresses work as before.
- The control API answers while saved adapters are still being loaded at startup.
- `vds-server --check-config` also checks scenarios and `VDS4E_ALLOWED_ORIGINS`.
- Resetting a device and unloading an adapter in use ask for confirmation in the
  Web UI.
- Dialogs keep the keyboard focus inside and return it when closed; clickable
  table rows work with the keyboard; error messages offer Retry.
- Device Library lists every device created from a package.
- Scheduled device events run at their own deadline and in deadline order across
  devices and connections, also without a topology, and appear in the event
  stream. Periodic events on the live server no longer drift.
- After a long pause, for example a suspended process, late device work becomes due
  at the current time instead of being replayed; work that is on time is not
  moved.
- `wait_for_event` after a rejected transfer can match an event of that transfer at
  once, without advancing time.
- Device behavior that loops without a delay is reported as an error.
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
- The device path on the Overview page fills the free height and no longer scrolls
  inside its panel.
- The installed service loads the `cuse` and `gpio-sim` modules itself. Before, it
  needed `pkexec`, which the package does not depend on.
- `vds-cli import dts` skips SPI devices that need a mode other than 0, with a
  message. Before, one such device made the whole import fail.
- A fault can be switched on one of several devices of the same model
  (`?device_id=`). Before, the request was refused but changed all of them.
- The transaction signal view and the Logic Analyzer draw the same signals. I2C
  shows the address frame, the NACK at the end of a read and failed transfers;
  short SPI responses are at the end of the transfer; UART responses follow the
  request; GPIO lines no longer show a false first edge.
- An event stream client whose cursor is newer than the server's newest event, for
  example after a restart without the event store, gets a `resync_required` notice
  and then all new events. The notice no longer waits for the next event.
- The `resync_required` notice of a slow event stream client arrives between the
  events around the gap. A client also gets it when the store has deleted all
  events after its cursor.
- Resetting a device reports the events of an earlier failed transfer before the
  reset, not after it.
- A fault that rejects a transfer creates a `fault_triggered` event in scenario
  runs too, so `wait_for_event` can match it.
- IDs of events that could not be written to the event store are no longer reused
  after a normal restart.
- After a server restart without the event store, the Web UI shows new events again
  without a page reload.
- A scenario reports the device events of a step that fails, also when it is the
  last step.
- `wait_for_event` no longer times out when the event is reported by its last time
  step. A run cancelled at that moment counts as skipped.
- An SPI command that fails after it started an operation, changed the state or
  applied a fault reports those events with the next result of the device.
- A failing device no longer stops other devices or hides their events.
- Cancelling a scenario also ends a long time step.
- Register values in the Web UI refresh after I2C transfers and state changes.
- Adapter changes made at the same time can no longer leave an older state in the
  saved adapter file.
- A failed SPI adapter can be unloaded when its helper program is missing or its
  device node belongs to another program.
- The GPIO helper removes its `gpio-sim` device when it is stopped during startup.
- GPIO and Ethernet adapters load after a quick server restart, while the
  previous helper is still ending.
- Removing a device package that cannot be removed no longer reports a failed
  installation.
- `vds-cli` rejects unknown options, extra arguments and missing option values
  with exit code 2 in every command.
- `device-package new` no longer leaves an invalid package behind, and accepts
  IDs that look like numbers.
- `vds-cli --help` names `vds-cli doctor` again, so the installer suggests it.
- One long `advance_time` step gives the same result as many short ones; a
  repeating event ran only once per step.
- Devices created by the packaged service could be opened only by root.
- SPI and GPIO devices belong to the user who started VDS4E from `run.sh` or
  `dev.sh`, as I2C devices already did.
- `vds-server` handles SIGTERM like Ctrl+C: it stops the adapter helpers, removes
  its socket and exits with 0. Loaded adapters are loaded again at the next start.
- An adapter whose helper process ended is shown in the error state with the
  reason, and can be loaded again or unloaded.
- SPI and I2C helpers of adapters loaded through the API no longer stop when the
  server thread that started them ends.
- A GPIO adapter loads again after its helper was killed. The leftover `gpio-sim`
  device is removed only when no running helper uses it.
- Upgrades keep a removed or edited `/etc/xdg/autostart/vds4e-tray.desktop`.
- `vds4e-tray-authorize` no longer leaves a temporary file when interrupted.
- The Install button in the registry list works with the keyboard.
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
