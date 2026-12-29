# I2C adapter: `i2c-cuse`

[Documentation](../../docs/README.md) · [Getting started](../../docs/guides/getting-started.md) · [Adapters](../../docs/guides/adapters.md) · [Device models](../../docs/device-models/README.md) · [Troubleshooting](../../docs/guides/troubleshooting.md)

## Purpose

`vds4e-i2c-cuse` creates `/dev/i2c-N` implementing the Linux `i2c-dev` ABI for
`i2c-tools` and applications that use `ioctl`.

## Architecture

One process represents one bus and maps slave addresses to runtime device IDs.
The messages of one ioctl reach the device as a single ordered request.

| File | Responsibility |
| --- | --- |
| `main.c` | process lifecycle, parent watching |
| `options.c` | command-line validation |
| `runtime.c` | CUSE operations, `i2c-dev` and SMBus ioctls |
| `transaction.c` | address lookup, error mapping, shared bridge |

## Requirements

- Linux with the `cuse` module (`/dev/cuse`)
- FUSE 3 development files to build
- privileges to open `/dev/cuse`

## Configuration

```sh
cmake -S adapters/i2c-cuse -B build/adapters/i2c-cuse
cmake --build build/adapters/i2c-cuse
```

| Option | Meaning |
| --- | --- |
| `--name i2c-N` | device node name (default `i2c-0`) |
| `--binding ADDR=DEVICE_ID` | repeatable, at least one, at most 128; address up to `0x3ff` |
| `--socket PATH` | data-plane socket (default `/tmp/vds4e.sock`) |
| `--parent-pid PID` | exit when that process exits |

## Endpoint examples

```sh
sudo modprobe cuse
sudo build/adapters/i2c-cuse/vds4e-i2c-cuse \
  --name i2c-0 \
  --binding 0x50=generic-i2c-register \
  --socket /tmp/vds4e.sock
```

The adapter sets mode `0660` and an owner as described in
[device-node permissions](../../docs/guides/spi.md#device-node-permissions).

## Standard tool usage

```sh
i2cdetect -y 0
i2cget -y 0 0x50 0x00
```

Depending on the address, `i2cdetect` probes with a read or a quick write. A
read probe consumes a byte from a register device.

## Supported operations

| ioctl | Behaviour |
| --- | --- |
| `I2C_FUNCS` | reports I2C and SMBus quick, byte, byte data, word data, I2C block |
| `I2C_SLAVE`, `I2C_SLAVE_FORCE` | selects the address for this open file |
| `I2C_TENBIT` | enables 10-bit address selection |
| `I2C_RETRIES`, `I2C_TIMEOUT` | accepted and ignored |
| `I2C_RDWR` | 1 to 42 messages of up to 4096 bytes, all to one address |
| `I2C_SMBUS` | quick, byte, byte data, word data (little endian), I2C block up to 32 bytes |

## Unsupported operations

| Request | Error |
| --- | --- |
| `I2C_RDWR` to several addresses, or flags other than `I2C_M_RD` and `I2C_M_TEN` | `ENOTSUP` |
| SMBus block data, process call, block process call | `ENOTSUP` |
| `I2C_SMBUS` before `I2C_SLAVE` | `EDESTADDRREQ` |
| 32-bit compatibility ioctls | `ENOSYS` |
| any other ioctl, including `I2C_PEC` | `ENOTTY` |
| `read()`, `write()` | not implemented |

Transaction errors:

| Condition | `errno` |
| --- | --- |
| no device bound at the address | `ENXIO` |
| device not found, or EEPROM write cycle in progress | `ENXIO` |
| register access violation or injected fault, including timeouts | `EIO` |

Clock speed, clock stretching, arbitration and electrical behaviour are not
modelled.

## Troubleshooting

See [`/dev/i2c-N` does not appear](../../docs/guides/troubleshooting.md#devspidevxy-or-devi2c-n-does-not-appear).

## Validation

- CTest: help output only (`ctest --test-dir build/adapters/i2c-cuse`).
- Real ABI: [`tests/e2e/drdy/i2c-gpio.sh`](../../tests/e2e/drdy/i2c-gpio.sh)
  uses `i2cdetect`, `i2cget` and `i2ctransfer`;
  [`devices.sh`](../../tests/e2e/drdy/devices.sh) adds `i2cset`, `i2cdump`, SMBus
  word reads and the BME280 and AT24C256 example programs. They are privileged and
  not part of the default CI, and they do not cover the SMBus block sizes.
