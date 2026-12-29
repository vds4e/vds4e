# Command-line guide

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

`vds-cli` checks the host, runs scenarios, authors device packages and manages
the adapters of a running server. The Debian package installs it. From a source
checkout, replace `vds-cli` with `cargo run --locked -p vds-cli --`.

| Command | Purpose | Needs a server |
| --- | --- | --- |
| `doctor` | Check kernel modules, adapters and configuration | no |
| `scenario run` | Run a scenario and write JSON or JUnit reports | no |
| `device-package` (alias `package`) | Create, validate, pack and publish packages | no |
| `import` | Draft packages from Device Tree or CMSIS-SVD files | no |
| `adapter` | List, create, bind, load and unload adapters | yes |
| `spi-transfer` | Send one SPI transaction to the data-plane socket | yes |

`vds-cli <COMMAND> --help` lists the options of every command and subcommand.

## Common rules

- Options may stand before or after positional arguments. `--option VALUE` and
  `--option=VALUE` are equivalent, and the last occurrence of a repeated option
  applies.
- Results go to standard output, errors and warnings to standard error.

| Exit code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | The command failed, a scenario did not pass, or `doctor` found a blocking problem |
| 2 | Unknown option, missing value or other usage error |

## Server configuration

`doctor`, `scenario run` and `adapter` read a server configuration. Without
`--config PATH` they use the first file that exists:

1. `config/vds-server.yaml` in the current directory
2. `/etc/vds4e/vds-server.yaml`, which the Debian package installs

## Manage adapters

The server must be running. Its address is the `control_address` of the
configuration above. Pass `--server URL` for a server started with another
address.

```shell
vds-cli adapter list
vds-cli adapter create i2c90 --bus i2c --bus-number 90
vds-cli adapter bind i2c90 generic-i2c-register --endpoint 0x48
vds-cli adapter load i2c90
```

In the `STATE` column of `list`, `pending` marks an unloaded adapter that the
server still loads as part of its startup. With `--json` it is `"unloaded"` with
`"restore_pending": true`.

`load` prints the Linux device it created. It may wait for the operating
system's authorization prompt; UART adapters need no privileges. Undo the steps
with `adapter unload i2c90` and `adapter unbind i2c90 generic-i2c-register`.

`adapter delete i2c90` deletes the adapter with its bindings and unloads it first
if needed. The devices stay.

| Bus | Required for `create` | `bind --endpoint` |
| --- | --- | --- |
| `spi` | `--bus-number` | chip select |
| `i2c` | `--bus-number` | I²C address, decimal or `0x` hexadecimal |
| `gpio` | `--line-count` | not used |
| `uart`, `ethernet` | `--bus-number` | not used |

When the server refuses a request, the command prints the server's message and
error code and exits with 1. Requests go directly to the server, not through a
configured HTTP proxy. The [API guide](api.md#host-adapters) describes the
underlying requests.

## Create and validate packages

```shell
vds-cli device-package new ./my-sensor --id my-sensor --name "My Sensor" --bus i2c
vds-cli device-package validate ./my-sensor
```

`new` writes a starter model for the bus and checks it. SPI, I²C, GPIO, UART and
Ethernet packages load in the server as they are. For `can`, `usb` and `custom`
it writes the package layout and warns that the server has no runtime for them.

`validate` checks the manifest, the runtime model and the behavior flow. The
[Device Package SDK](../development/device-package-sdk.md) covers authoring,
packing and publishing.

## Import hardware descriptions

```shell
vds-cli import dts board.dts --output drafts/
vds-cli import svd chip.svd --output drafts-svd/ --peripheral SENSOR1
```

The output directory must be absent or empty. Every draft is load-checked.

`import dts` drafts the SPI, I²C and GPIO peripherals of a Device Tree and the
interrupt wiring between them; see [topology](topology.md). SPI devices that need
a mode other than 0 are reported as skipped.

`import svd` drafts one I²C register package per peripheral. Repeat
`--peripheral` to select several; without it, every peripheral that can be
drafted is imported and the others are reported as skipped. An SVD file describes
memory-mapped registers, so review the draft against the datasheet:

- Registers keep their SVD offsets. Wider registers become bytes, least
  significant byte first, named `NAME_0`, `NAME_1` and so on.
- A bit field that crosses a byte boundary is split and each part is named after
  its bits: `LIMIT[3:0]` in one byte and `LIMIT[7:4]` in the next.
- A bit field outside its register is left out, with a warning.
- The register address has one byte, or up to four if the offsets need more.
- A peripheral with two registers at one offset cannot be drafted.

SPI packages cannot be drafted from an SVD file, because it does not describe
SPI commands. Start with `device-package new --bus spi` instead.

## Use in scripts

These commands accept `--json` and print one JSON document:

| Command | Content |
| --- | --- |
| `doctor` | `status`, `checks`, `buses` |
| `device-package validate` | `valid`, then the package details or `error` |
| `device-package list` | `owner`, `packages` with `name`, `image`, `html_url` |
| `import dts` | `packages`, `connections`, `skipped`, `topology`, `summary` |
| `import svd` | `device`, `packages`, `skipped`, `warnings` |
| `adapter ...` | the server's answer, as in the [API guide](api.md#host-adapters) |

All but `adapter` include a `schema_version`. `scenario run` prints its JSON
result by default; use `--json-output` and `--junit-output` to write files.

```shell
vds-cli device-package validate ./my-sensor --json | jq -e .valid
```

If a command fails, its message is on standard error and the exit code is not
zero. `device-package validate --json` also prints the document for an invalid
package.
