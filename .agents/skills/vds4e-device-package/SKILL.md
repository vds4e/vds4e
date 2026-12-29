---
name: vds4e-device-package
description: Model a new device or change a VDS4E device package (manifest, runtime model, behavior flow, scenarios, README) for SPI, I2C, GPIO, UART or Ethernet, and prove it on the real runtime. Use when asked to add a chip or peripheral, write a register map, or extend a package under device-models/.
---

# VDS4E: device model development

Read first: the [Device Package SDK](../../../docs/development/device-package-sdk.md) (layout, manifest, runtime drivers, CLI), the [behavior-flow reference](../../../docs/device-models/device-behavior-flow-reference.md), the [scenario format](../../../docs/development/scenario-format.md), the bus guide in `docs/guides/`, and the closest package in `device-models/examples/`.

1. **Pick the runtime driver** from the bus profile table in the SDK. If the chip needs behavior that no driver has, stop and say so: a new driver is an architecture change (ADR), not package work.
2. **Scaffold** with `vds-cli device-package new` (syntax in the SDK).
3. **Model from the datasheet**, not from what one driver happens to do: reset values, access modes including read-clear, commands, states, timed operations, faults. Cite title, revision and section in the package docs. Only publicly documented parts; copy no material that may not be redistributed.
4. **Write scenarios** for every declared command, transition and fault. Take action names, field names, error codes and JSON shapes from the schemas and the code (`code()` in `crates/vds-core/src/device.rs`, `crates/vds-scenario/src/`), never from memory or prose.
5. **Validate** with `cargo run -p vds-cli -- device-package validate <dir>`. This checks the manifest, loads the runtime model with its behavior flow, and starts the runtime driver. It does not run scenarios.
6. **Execute every scenario on the real engine.** Schema-valid scenarios can still fail. With a configuration that lists the package:

   ```shell
   export VDS4E_DEVICE_STORE="$(mktemp -d)"
   cargo run -q -p vds-cli -- scenario run <dir>/scenarios/<file>.yaml --config <config.yaml>
   ```

   Read the exit status, the step results and the [coverage](../../../docs/development/scenario-coverage.md) line; explain anything declared but not exercised.
7. **Document.** Start the README from `tools/docs/templates/device-readme.md`, then generate the tables with `python3 tools/docs/device_docs.py <dir>`; never edit between the markers. An example package also needs its row in [the device index](../../../docs/device-models/README.md).
8. **Real tool** (only on request, may need privileges): [vds4e-adapter-validation](../vds4e-adapter-validation/SKILL.md).

## Pitfalls

- Packages under `device-models/examples/` are loaded from a copy in the user's device store. Point `VDS4E_DEVICE_STORE` at a scratch directory so that a run neither touches nor depends on it.
- Every directory under `device-models/examples/` is installed by `./install` and therefore ships in the Debian package.
- `runtime-data/` is generated output, not package source.

Done when: validate passes, every scenario has run and passed, README tables are current, and the report lists datasheet behavior that is not modelled.
