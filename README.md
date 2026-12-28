<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/hero-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/hero-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg">
  <img alt="VDS4E: virtual SPI, I2C, GPIO, UART and Ethernet devices behind standard Linux interfaces" src="docs/assets/hero-light.svg" width="100%">
</picture>

# VDS4E: Virtual Device Simulator for Embedded

**Run and test Embedded Linux applications on an x86_64 workstation against virtual peripherals, without the target board.**

VDS4E exposes stateful device models through the interfaces your application
already uses: `/dev/spidevX.Y`, `/dev/i2c-N`, `/dev/gpiochipN`, a PTY and a TAP
network interface. Build the same source for x86_64 and run it unchanged; no
VDS4E header, API or mock goes into the application.

[![Build and Test](https://img.shields.io/github/actions/workflow/status/vds4e/vds4e/ci.yml?branch=main&label=build%20and%20test)](https://github.com/vds4e/vds4e/actions/workflows/ci.yml)
[![Release workflow](https://img.shields.io/github/actions/workflow/status/vds4e/vds4e/release.yml?label=release%20workflow)](https://github.com/vds4e/vds4e/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/vds4e/vds4e?label=release)](https://github.com/vds4e/vds4e/releases/latest)
[![Platform: Linux x86_64](https://img.shields.io/badge/platform-Linux%20x86__64-555)](#install)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

[Install](#install) · [First simulation](#first-successful-simulation) · [Device library](#device-library) · [Architecture](#architecture) · [Documentation](docs/README.md) · [Website](https://vds4e.dev) · [Product film](https://vds4e.dev/#product-film)

![VDS4E workbench overview: the application under test, the I2C, SPI and UART host adapters and the virtual devices bound to them, with the latest scenario run](docs/images/workbench-overview.png)

<sub>Workbench built from <code>main</code>. The UART adapter is loaded and carrying traffic; the CUSE adapters wait for host authorization.</sub>

## Why VDS4E

Mocks replace parts of the application under test. Full-system emulators model
far more of the machine than application-level tests usually need. VDS4E works
at the boundary between the application and its device interfaces.

- **Normal Linux ABI.** Device nodes, ioctls, libgpiod and termios, exercised by
  your code and by standard tools.
- **Stateful devices.** Registers, bitfields, memory, state machines, timed
  operations, faults and reset behavior, declared in versioned device packages.
- **Cross-device behavior.** A modeled DRDY or IRQ output can drive a GPIO line,
  so the application sees a real edge and then reads the sensor.
- **Observable and automatable.** Transactions, registers and state in a browser
  workbench; headless scenarios with JSON and JUnit results.

VDS4E is not a CPU or board emulator. See [Limitations](#limitations).

### How VDS4E compares

| Tool | Target layer | App changes | Execution | What it does not cover |
| --- | --- | --- | --- | --- |
| **VDS4E** | Embedded Linux userspace apps | None (real `/dev/*` ABI) | Native host speed + virtual time | ARM CPU instructions, kernel drivers, analog/electrical timing |
| **QEMU / Renode** | Full SoC, kernel, RTOS, bare-metal | None (unmodified ELF) | Instruction emulation | Heavier setup when you only test Linux userspace apps |
| **Wokwi** | Microcontrollers (ESP32, STM32, RP2040) | None (MCU firmware) | Browser / local MCU simulator | Embedded Linux userspace / Yocto |
| **Physical HIL** | Final target PCB + real silicon | None (real hardware) | Wall-clock real time | Scarce boards, slower CI bring-up |

## Install

Releases ship an `amd64` Debian package (**v0.2.0**) for Ubuntu 22.04, Ubuntu 24.04,
Debian 12, and derivatives. Install or upgrade with one command (verifies SHA-256
and package metadata before invoking APT):

```shell
curl -fsSL https://vds4e.dev/install.sh | bash
```

Then verify your host prerequisites and start the workbench:

```shell
vds-cli doctor
vds4e
```

[Installing a release](docs/guides/installation.md) also covers manual checksum
verification, unattended use, and upgrades.

Open `http://127.0.0.1:8080/`. One process serves the workbench, the REST API,
the WebSocket event stream and the Unix-socket data plane. The package installs
a systemd unit but does not enable it (`sudo systemctl enable --now vds4e`),
and it does not load kernel modules.

v0.2.0 includes the SPI, I²C, GPIO, UART, and Ethernet TAP adapters, `vds-cli doctor`,
`vds-cli import dts`, Bosch BME280, `send_i2c` scenarios, and scenario coverage.

### From source

Install the [prerequisites](docs/guides/getting-started.md#prerequisites)
(C toolchain, FUSE 3, Rust via `rustup`, Node.js), then:

```shell
git clone https://github.com/vds4e/vds4e.git
cd vds4e
./run.sh
```

`run.sh` asks for `sudo` once for the privileged adapters and starts the server
and the development Web UI on port 4174. The development UI listens on all
network interfaces and forwards to the unauthenticated control API; use
`VDS_WEB_HOST=127.0.0.1 ./run.sh` to keep it local. For a staged build and
installation use `./configure && ./build.sh && sudo ./install`. Details are in
[Getting started](docs/guides/getting-started.md).

## First successful simulation

### A headless scenario, no privileges and no server

With the installed package:

```shell
vds-cli scenario run \
  /usr/share/vds4e/device-models/micron-mt25ql256aba8esf-0sit/scenarios/01-read-jedec-id.yaml \
  --config /etc/vds4e/vds-server.yaml \
  --json-output /tmp/result.json \
  --junit-output /tmp/result.xml
```

From a source checkout, replace `vds-cli` with `cargo run -p vds-cli --`, the
scenario path with
`device-models/examples/micron-mt25ql256aba8esf-0sit/scenarios/01-read-jedec-id.yaml`
and the configuration with `config/vds-server.yaml`.

Exit status 0 and `"status": "passed"` in `/tmp/result.json` mean the flash
model answered its JEDEC ID read.

### A real Linux device node, unprivileged UART

With `vds4e` running, create a UART adapter, bind the bundled responder and load
it (the same steps are available on the **Adapters** page):

```shell
API=http://127.0.0.1:8080/api/v1
curl -s -H 'content-type: application/json' $API/adapters \
  -d '{"id":"uart0","name":"UART 0","bus_type":"uart","bus_number":0}'
curl -s -H 'content-type: application/json' $API/adapters/uart0/bindings \
  -d '{"device_id":"generic-uart-responder","endpoint":0}'
curl -s -X POST $API/adapters/uart0/load
```

The last response reports `"device_path": "/dev/pts/N"`. Point the example
client at that path. From source, build it with
`./examples/run_all.sh --build-only` and run
`examples/generic-uart-embedded/uart_ping`:

```shell
uart_ping /dev/pts/N
# PONG
```

SPI, I²C, GPIO and Ethernet follow the same create, bind and load steps and need
host kernel support and authorization; see
[Host adapters](docs/guides/adapters.md). On `main`,
`vds-cli doctor [--json]` checks the host for what is missing without changing
it.

## Supported Linux interfaces

| Interface | Linux endpoint | Device runtime | Typical clients | Privileges |
| --- | --- | --- | --- | --- |
| [SPI](docs/guides/spi.md) | `/dev/spidevX.Y` (CUSE) | `generic-spi-command` | `spidev_test`, spidev applications | CUSE, root setup |
| [I²C](docs/guides/i2c.md) | `/dev/i2c-N` (CUSE) | `generic-i2c-register`, `at24c-eeprom` | `i2c-tools`, `i2c-dev` applications | CUSE, root setup |
| [GPIO](docs/guides/gpio.md) | `/dev/gpiochipN` (kernel `gpio-sim`) | `generic-gpio-bank` | libgpiod tools and applications | `gpio-sim`, root setup |
| [UART](docs/guides/uart.md) | `/dev/pts/N` (PTY) | `generic-uart-responder` | `stty`, termios applications | none |
| [Ethernet](docs/guides/ethernet.md) | TAP `vdsN` | `generic-ethernet-host`: ARP and IPv4 ICMP Echo only | `ip`, `ping`, `tcpdump` | `CAP_NET_ADMIN` |

QSPI lane widths and DTR settings are validated on the native VDS4E transaction
path, not through `spidev`. CAN and USB are not implemented.

## Workbench

The browser workbench is bundled with the server: live device path, register and
bitfield editing, transaction capture, logic-analyzer view, behavior-flow and
scenario editors, fault control and adapter management. It is a client of the
runtime, so everything it shows also works headless.

<details>
<summary>More screenshots (built from <code>main</code>)</summary>

![Devices page with the register map and bitfield inspector of the MT25QL256 flash model](docs/images/workbench-devices.png)
<sub>Register map, bitfield inspector and recent transactions of one device.</sub>

![Transactions page showing captured UART traffic and its signal view](docs/images/workbench-transactions.png)
<sub>Transaction capture with decoded bytes and a reconstructed signal view. The waveform is derived from the transaction, not measured.</sub>

![Adapters page with a BME280 bound to an I2C adapter awaiting CUSE authorization](docs/images/workbench-adapters.png)
<sub>Adapter bindings, device nodes and the reason an adapter cannot load yet.</sub>

</details>

The control API and event stream are described in the
[API guide](docs/guides/api.md).

## Device library

A device is a self-contained package: manifest, runtime model, and optionally
behavior flows, scenarios, fixtures, documentation and assets.

| Package | Bus | What it models |
| --- | --- | --- |
| [micron-mt25ql256aba8esf-0sit](device-models/examples/micron-mt25ql256aba8esf-0sit/README.md) | SPI | Serial NOR flash |
| [generic-spidev](device-models/examples/generic-spidev/README.md) | SPI | Command/response device |
| [spi-sensor-drdy](device-models/examples/spi-sensor-drdy/README.md) | SPI | Sensor with a data-ready output |
| [atmel-at24c128](device-models/examples/atmel-at24c128/README.md), [atmel-at24c256](device-models/examples/atmel-at24c256/README.md) | I²C | EEPROM with page and write-cycle behavior |
| [generic-i2c-register](device-models/examples/generic-i2c-register/README.md) | I²C | Register device |
| [i2c-sensor-drdy](device-models/examples/i2c-sensor-drdy/README.md) | I²C | Sensor with a data-ready output |
| [bosch-bme280](device-models/examples/bosch-bme280/README.md) | I²C | Environmental sensor profile with fixed fixture readings |
| [generic-gpio-bank](device-models/examples/generic-gpio-bank/README.md) | GPIO | 32-line bank |
| [generic-uart-responder](device-models/examples/generic-uart-responder/README.md) | UART | Request/response peer |
| [ethernet-icmp-host](device-models/examples/ethernet-icmp-host/README.md) | Ethernet | ARP and ICMP Echo host |

The [device index](docs/device-models/README.md) has each model's scope.

```shell
vds-cli device-package new ./my-sensor --id my-sensor --name "My Sensor" --bus i2c
vds-cli device-package validate ./my-sensor
```

See the [Device Package SDK](docs/development/device-package-sdk.md), the
[behavior-flow reference](docs/device-models/device-behavior-flow-reference.md),
the [schemas](schemas/) and the
[first virtual device tutorial](docs/tutorials/first-virtual-device.md).

<details>
<summary>Draft packages from a Device Tree (<em>on <code>main</code></em>)</summary>

```shell
vds-cli import dts board.dts --output drafts/
```

The importer drafts a package for each enabled SPI, I²C and GPIO peripheral.
`drafts/board.md` lists bus controllers, endpoints (chip select or I²C
address), compatible strings, interrupts, skipped nodes and the
`device_packages` entries to add to the server configuration. When a
peripheral's `interrupt-parent` is a GPIO controller of the board, the importer
also drafts that controller as a GPIO bank and writes `drafts/topology.yaml`,
connecting the peripheral's `irq` output (driven by bit 0 of a placeholder
`IRQ_STATE` register) to the line named by `interrupts`. Drafts are load-checked
before the command succeeds. Pass `--include-disabled` to include
`status = "disabled"` nodes.

The `vds-importer` crate can also draft models from CMSIS-SVD register
descriptions. Drafts are starting points: device behavior is not extracted from
a hardware description and must be reviewed and completed by the model author.

</details>

## Faults and scenarios

[Scenarios](docs/development/scenario-format.md) are YAML files in a device package: reset, SPI transfers, clock
advance, fault enable and disable, assertions and event waits. On `main` they
also have `send_i2c`.

Fault definitions target a command, register, device or state, trigger always,
on the first N, every Nth or an exact operation, and can time out, delay, return
an error, drop, corrupt a response, or force or stick a register value. On
`main`, generic I²C register devices support faults too.

Headless runs use a manual virtual clock, so timed operations reproduce
independently of host speed. The live server uses a real-time clock and is
subject to normal scheduling jitter; VDS4E does not claim bit-for-bit
determinism for live processes.

Signal outputs can be wired to GPIO lines with a
[board topology](docs/guides/topology.md): sensor DRDY, GPIO edge in
`/dev/gpiochipN`, bus read, flag cleared.

## Using VDS4E in CI

`vds-cli scenario run` needs no server, Web UI or privileges, returns a non-zero
exit status on failure and writes JSON and [JUnit](docs/development/junit-export.md)
reports. On `main`, results also report
[scenario coverage](docs/development/scenario-coverage.md) of the declared
commands, registers, states, transitions and faults. Coverage is informational
and does not fail a run.

Tests that go through real device nodes need a privileged runner or a VM with
CUSE and `gpio-sim`; the repository keeps them in a manually started
[Device ABI E2E workflow](.github/workflows/e2e-abi.yml). See
[Testing](docs/guides/testing.md).

## Architecture

```mermaid
flowchart TB
    app["Embedded Linux application or standard tool<br/>native x86_64, no VDS4E API"]
    subgraph adapters["Host adapters: Linux ABI only, no device semantics"]
        direction TB
        spi["SPI CUSE"]
        i2c["I2C CUSE"]
        gpio["GPIO gpio-sim"]
        uart["UART PTY"]
        eth["Ethernet TAP"]
    end
    runtime["vds-server: authoritative runtime<br/>device registry, registers, state, virtual time, faults, topology"]
    packages[("Declarative device packages")]
    ui["Web UI and API clients"]

    app -->|"Linux userspace ABI"| adapters
    adapters -->|"data plane: Protobuf over a Unix socket"| runtime
    packages -->|"loaded at startup"| runtime
    ui <-->|"control plane: REST and WebSocket"| runtime
```

The server owns device state. Adapters only translate Linux ABIs, the Web UI is
a control and observability client, bus transactions never travel over REST,
and privileged kernel integration stays outside the core runtime. The
[architecture document](VDS4E_ARCHITECTURE.md) and the
[decision records](docs/adr/README.md) are authoritative.

## Examples

Ordinary C programs that use only Linux interfaces:

| Example | Interface |
| --- | --- |
| [Micron MT25QL256](examples/micron-mt25ql256-embedded/) | SPI `spidev` |
| [Atmel AT24C256](examples/atmel-at24c256-embedded/) | I²C `i2c-dev` |
| [GPIO tool](examples/generic-gpio-embedded/) | libgpiod |
| [UART ping](examples/generic-uart-embedded/) | PTY |

The [BME280 reader](examples/bosch-bme280-embedded/) uses
`i2c-dev`. `./examples/run_all.sh --build-only` compiles the examples;
without the flag it also runs them against the device nodes it finds.

## Documentation

| Start here | |
| --- | --- |
| [Getting started](docs/guides/getting-started.md) | prerequisites, development workspace, build and install |
| [Device models](docs/device-models/README.md) | bundled packages and their scope |
| [Host adapters](docs/guides/adapters.md) | the Linux-facing endpoints |
| [Troubleshooting](docs/guides/troubleshooting.md) | CUSE, gpio-sim, permissions, PTY, configuration |
| [Documentation index](docs/README.md) | everything else |

## Limitations

VDS4E simulates peripherals functionally. It does not model:

- CPU instructions, a SoC or a board boot, and it does not run ARM binaries;
- electrical behavior, signal integrity, analog behavior or bus timing;
- controller DMA or interrupt timing, or physical UART framing errors and modem
  lines;
- Ethernet beyond ARP and IPv4 ICMP Echo, or any CAN or USB device;
- full-system checkpoint and restore, or record and replay.

The project is pre-1.0. Publishing and installing device packages through an
OCI registry is experimental, and no published package is offered yet.

Use QEMU or Renode when you need CPU or SoC emulation, and real hardware or
hardware-in-the-loop for electrical and timing validation. For replaying
recorded devices without privileges,
[umockdev](https://github.com/martinpitt/umockdev) may be a lighter fit.

## Roadmap

Planned work includes richer Ethernet behavior, a package registry, snapshot and
replay, and more model authoring tools. Nothing there is a release commitment:
[docs/ROADMAP.md](docs/ROADMAP.md).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities privately as
described in [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE).

## Maintainer

VDS4E is developed independently by Hakan Kaya
([@haknkayaa](https://github.com/haknkayaa)).
Contact: [hakan@vds4e.dev](mailto:hakan@vds4e.dev) · [vds4e.dev](https://vds4e.dev)
