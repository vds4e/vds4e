# SPI adapter: `spi-cuse`

[Documentation](../../docs/README.md) · [Getting started](../../docs/guides/getting-started.md) · [Adapters](../../docs/guides/adapters.md) · [Device models](../../docs/device-models/README.md) · [Troubleshooting](../../docs/guides/troubleshooting.md)

## Purpose

`vds4e-spi-cuse` creates a character device such as `/dev/spidev0.0` that
implements a subset of the Linux spidev ABI. Dynamically and statically linked
applications open it directly; no `LD_PRELOAD` is involved.

## Architecture

One process serves one chip select and forwards each transfer to one runtime
device over the Unix socket.

| File | Responsibility |
| --- | --- |
| `main.c` | process lifecycle, parent watching |
| `options.c` | command-line validation |
| `runtime.c` | CUSE operations and spidev ioctls |
| `transaction.c` | transfer mapping, error mapping, shared bridge |

## Requirements

- Linux with the `cuse` module (`/dev/cuse`)
- FUSE 3 development files (`fuse3` through `pkg-config`) to build
- privileges to open `/dev/cuse`

## Configuration

```sh
cmake -S adapters/spi-cuse -B build/adapters/spi-cuse
cmake --build build/adapters/spi-cuse
```

| Option | Meaning |
| --- | --- |
| `--name spidevB.C` | device node name (default `spidev0.0`) |
| `--device-id ID` | runtime device ID (required) |
| `--socket PATH` | data-plane socket (default `/tmp/vds4e.sock`) |
| `--parent-pid PID` | exit when that process exits |

## Endpoint examples

With `vds-server` running:

```sh
sudo modprobe cuse
sudo build/adapters/spi-cuse/vds4e-spi-cuse \
  --name spidev0.0 \
  --device-id micron-mt25ql256aba8esf-0sit \
  --socket /tmp/vds4e.sock
```

The node is removed when the process stops. The adapter sets mode `0660` and an
owner as described in
[device-node permissions](../../docs/guides/spi.md#device-node-permissions).

## Standard tool usage

```sh
sudo spidev_test -D /dev/spidev0.0 -v -p '\x9f\x00\x00\x00'
```

Use the distribution's `spidev_test` package, or build `tools/spi/spidev_test.c`
from the upstream Linux source.

## Supported operations

| ioctl | Behaviour |
| --- | --- |
| `SPI_IOC_RD_MODE`, `SPI_IOC_RD_MODE32` | returns the mode (0) |
| `SPI_IOC_WR_MODE`, `SPI_IOC_WR_MODE32` | accepts 0; other values fail with `EINVAL` |
| `SPI_IOC_RD_LSB_FIRST`, `SPI_IOC_WR_LSB_FIRST` | MSB first only (0) |
| `SPI_IOC_RD_BITS_PER_WORD`, `SPI_IOC_WR_BITS_PER_WORD` | 8; writing 0 selects 8 |
| `SPI_IOC_RD_MAX_SPEED_HZ`, `SPI_IOC_WR_MAX_SPEED_HZ` | stored per open file, default 1 MHz; 0 fails with `EINVAL` |
| `SPI_IOC_MESSAGE(0)` | succeeds, no transfer |
| `SPI_IOC_MESSAGE(1)` | one transfer of up to 3900 bytes |

Per transfer, `speed_hz` and `bits_per_word` override the file settings, and
`tx_nbits`/`rx_nbits` of 2 or 4 are passed to the runtime as dual or quad lane
widths. The rate is always STR with no dummy cycles.

A missing `tx_buf` transmits zeros. The response is placed at the end of
`rx_buf`; earlier bytes are zero, and a longer response is truncated.

## Unsupported operations

| Request | Error |
| --- | --- |
| more than one transfer per message | `ENOTSUP` |
| `delay_usecs`, `cs_change`, `word_delay_usecs` or `pad` not zero | `ENOTSUP` |
| transfer longer than 3900 bytes | `EMSGSIZE` |
| `read()`, `write()` | `ENOTSUP` |
| 32-bit compatibility ioctls | `ENOSYS` |
| any other ioctl | `ENOTTY` |

Runtime failures reach the caller as `errno`:

| Runtime result | `errno` |
| --- | --- |
| device not found | `ENODEV` |
| unknown opcode | `EPROTO` |
| invalid request, unknown register, invalid state event | `EINVAL` |
| register access or state rejects the command | `EACCES` |
| register value overflow | `ERANGE` |
| device busy | `EBUSY` |
| injected timeout | `ETIMEDOUT` |
| other faults and internal errors | `EIO` |

## Troubleshooting

See [`/dev/spidevX.Y` does not appear](../../docs/guides/troubleshooting.md#devspidevxy-or-devi2c-n-does-not-appear).

## Validation

- CTest: help output and device-name rejection
  (`ctest --test-dir build/adapters/spi-cuse`).
- Real ABI: [`tests/e2e/drdy/spi-gpio.sh`](../../tests/e2e/drdy/spi-gpio.sh)
  drives the adapter with the upstream `spidev_test`;
  [`devices.sh`](../../tests/e2e/drdy/devices.sh) adds the MT25QL256 example
  program (identify, erase, program, read). They are privileged and not part of the
  default CI.
