# VDS4E documentation

This directory is the documentation entry point for contributors and users who
need more detail than the project README.

## Start here

| Goal | Read |
| --- | --- |
| Install a release | [Installing a release](guides/installation.md) |
| Build or develop VDS4E | [Getting started](guides/getting-started.md) |
| Build a first virtual peripheral | [First virtual device tutorial](tutorials/first-virtual-device.md) |
| Diagnose a local setup problem | [Troubleshooting](guides/troubleshooting.md) |

## Use

| Goal | Read |
| --- | --- |
| Browse the bundled device models | [Device model index](device-models/README.md) |
| Choose a Linux-facing endpoint | [Host adapter index](guides/adapters.md) |
| Use the command line | [`vds-cli` guide](guides/cli.md) |
| Write a scenario | [Scenario format](development/scenario-format.md) |
| Work with one bus | [SPI](guides/spi.md), [I²C](guides/i2c.md), [GPIO](guides/gpio.md), [UART](guides/uart.md), [Ethernet TAP](guides/ethernet.md) |
| Connect device signals to GPIO | [Topology guide](guides/topology.md) |
| Automate or control the server | [Control-plane API](guides/api.md), [MCP server](guides/mcp.md) |
| Publish results to CI | [JUnit export](development/junit-export.md), [Scenario coverage](development/scenario-coverage.md) |

## Author and contribute

| Goal | Read |
| --- | --- |
| Create device packages | [Device Package SDK](development/device-package-sdk.md) |
| Author behavior flows | [Behavior-flow reference](device-models/device-behavior-flow-reference.md), [visual behavior authoring](development/visual-device-behavior-authoring.md) |
| Author scenarios in the Web UI | [Visual scenario authoring](development/visual-scenario-authoring.md) |
| Contribute code | [Contributing](../CONTRIBUTING.md), [repository layout](development/repository-layout.md) |
| Run and understand tests | [Testing guide](guides/testing.md) |
| Build a release | [Release guide](guides/releases.md) |

## Design

| Goal | Read |
| --- | --- |
| Understand the architecture | [Architecture](../VDS4E_ARCHITECTURE.md) |
| Review design decisions | [Architecture Decision Records](adr/README.md) |
| See planned work | [Roadmap](ROADMAP.md) |

## Documentation layers

The project keeps documentation at three levels:

1. **README:** product overview, quick start, supported interfaces and project
   boundaries.
2. **Guides and references:** operational workflows, device-package authoring,
   testing, release procedures and troubleshooting.
3. **Architecture and ADRs:** authoritative design constraints and the history
   behind architectural decisions.

If implementation and documentation disagree, treat
[VDS4E_ARCHITECTURE.md](../VDS4E_ARCHITECTURE.md) and accepted ADRs as the
architectural source of truth, then update stale operational documentation with
the implementation change.

## Keeping documentation current

Documentation changes should accompany changes to public commands, configuration,
schemas, Linux ABI behavior, device-package contracts or release workflows.
Avoid documenting future components as if they already execute. Planned
capabilities belong in the [roadmap](ROADMAP.md).

Image assets: [`images/`](images/) holds application screenshots and
[`assets/`](assets/) the README artwork (`python3 docs/assets/generate_hero.py`).
See the [visual asset audit](development/visual-assets.md) for provenance and
capture instructions.

---

[Home](../README.md) · [Install](../README.md#install) · [Getting started](guides/getting-started.md) · [Device models](device-models/README.md) · [Host adapters](guides/adapters.md) · [Architecture](../VDS4E_ARCHITECTURE.md) · [Examples](../README.md#examples) · [Troubleshooting](guides/troubleshooting.md) · [Roadmap](ROADMAP.md) · [Contributing](../CONTRIBUTING.md)
