# Host adapters

[Documentation](../README.md) · [Getting started](getting-started.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

A host adapter exposes virtual devices through a normal Linux interface.
Applications use that interface; they do not link to VDS4E.

```text
application -> Linux device interface -> host adapter
            -> Unix-socket transaction data plane -> device runtime
```

| Bus | Endpoint | Mechanism | Devices per adapter | Privilege | How-to | Reference |
| --- | --- | --- | --- | --- | --- | --- |
| SPI | `/dev/spidevX.Y` | CUSE | one per chip select | CUSE | [SPI](spi.md) | [spi-cuse](../../adapters/spi-cuse/README.md) |
| I2C | `/dev/i2c-N` | CUSE | one per address, up to 128 | CUSE | [I2C](i2c.md) | [i2c-cuse](../../adapters/i2c-cuse/README.md) |
| GPIO | `/dev/gpiochipX` | kernel `gpio-sim` | one | root | [GPIO](gpio.md) | [gpio-sim](../../adapters/gpio-sim/README.md) |
| UART | `/dev/pts/N` | pseudoterminal | one | none | [UART](uart.md) | [uart-pty](../../adapters/uart-pty/README.md) |
| Ethernet | `vdsN` | TAP | one | `CAP_NET_ADMIN` | [Ethernet](ethernet.md) | [ethernet-tap](../../adapters/ethernet-tap/README.md) |

[`adapters/bridge`](../../adapters/bridge/) is the C transport library the
helpers share; it is not an adapter.

## Lifecycle

Adapters are server resources: create one, bind runtime devices, then load it,
from the Web UI or the [control-plane API](api.md#host-adapters). The server
starts the helper process and stops it on unload. An SPI adapter accepts new
chip selects while loaded; the other adapters must be unloaded to change their
bindings. A device can be bound to only one adapter.

## Server environment variables

| Variable | Effect |
| --- | --- |
| `VDS4E_ADAPTER_AUTH` | `sudo` uses a cached `sudo` credential; otherwise `pkexec` prompts |
| `VDS4E_ADAPTER_STATE` | adapter state file (default `~/.vds4e/adapters.json`) |
| `VDS4E_FLOW_STATE` | directory of [applied behavior flows](../device-models/device-behavior-flow-reference.md#run-an-edited-flow) (default `~/.vds4e/flows`) |
| `VDS4E_SPI_CUSE_EXECUTABLE` | SPI helper path |
| `VDS4E_I2C_CUSE_EXECUTABLE` | I2C helper path |
| `VDS4E_GPIO_SIM_EXECUTABLE` | GPIO helper path |
| `VDS4E_GPIO_SIM_CONFIGFS` | `gpio-sim` configfs directory |
| `VDS4E_UART_PTY_EXECUTABLE` | UART helper path |
| `VDS4E_ETHERNET_TAP_EXECUTABLE` | Ethernet helper path |

Without an override the server looks for each helper under `build/adapters/`,
then `/usr/local/bin` and `/usr/bin`.

## Problems

See [Troubleshooting](troubleshooting.md).
