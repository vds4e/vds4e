# GPIO adapter: `gpio-sim`

[Documentation](../../docs/README.md) · [Getting started](../../docs/guides/getting-started.md) · [Adapters](../../docs/guides/adapters.md) · [Device models](../../docs/device-models/README.md) · [Troubleshooting](../../docs/guides/troubleshooting.md)

## Purpose

`vds4e-gpio-sim` provisions a kernel `gpio-sim` controller. The kernel creates a
real `/dev/gpiochipX`, so libgpiod tools and applications work unchanged.

## Architecture

The kernel implements the GPIO character-device ABI, line requests and edge
events; the helper does not emulate any ioctl. It creates the controller through
configfs, then about every 10 ms reads each line's direction and level, exchanges
them with one runtime device and sets the pull of lines whose device level
changed. A level change shorter than that interval can be missed.

| File | Responsibility |
| --- | --- |
| `main.c` | lifecycle coordination |
| `options.c` | command-line validation |
| `configfs.c` | controller creation and removal |
| `recovery.c` | directory lock, removal of a leftover controller |
| `runtime.c` | line synchronization |

## Requirements

- Linux with `CONFIG_GPIO_SIM` (the `gpio-sim` module)
- configfs mounted at `/sys/kernel/config`
- root privileges

## Configuration

```sh
cmake -S adapters/gpio-sim -B build/adapters/gpio-sim
cmake --build build/adapters/gpio-sim
```

| Option | Meaning |
| --- | --- |
| `--name NAME` | configfs directory name: letters, digits, `-`, `_` (required) |
| `--label LABEL` | chip label (required) |
| `--lines COUNT` | 1 to 1024 (required) |
| `--device-id ID` | runtime device ID (required) |
| `--socket PATH` | data-plane socket (required) |
| `--line-name NAME` | repeat once per line, 1 to 31 characters; default `GPIOn` |
| `--configfs-root PATH`, `--sysfs-root PATH` | alternative kernel paths |

The line count must equal the number of lines the device model declares.

## Endpoint examples

```sh
sudo modprobe gpio-sim
sudo build/adapters/gpio-sim/vds4e-gpio-sim \
  --name vds4e-gpio0 \
  --label "VDS4E GPIO 0" \
  --lines 32 \
  --device-id generic-gpio-bank-32 \
  --socket /tmp/vds4e.sock
```

The first stdout line is the assigned `/dev/gpiochipX` path. `SIGINT` or
`SIGTERM` removes the controller. The helper sets mode `0660` and an owner on the
node as described in
[device-node permissions](../../docs/guides/spi.md#device-node-permissions).

## Standard tool usage

```sh
gpiodetect
gpioinfo gpiochipX                 # libgpiod 1.x
gpioget -c gpiochipX 16            # libgpiod 2.x
```

## Supported operations

Whatever the kernel offers for a `gpio-sim` chip: line information, input and
output requests and edge events. The device model sees the host's direction and
output level for each line.

## Unsupported operations

- Drive strength, slew rate, debounce timing and electrical behaviour are not
  modelled by VDS4E.
- Binding more than one runtime device to a controller.

## Troubleshooting

See [no `/dev/gpiochipX` appears](../../docs/guides/troubleshooting.md#no-devgpiochipx-appears).
A helper killed with `SIGKILL` leaves its configfs directory behind. The next
start with the same name waits about two seconds for a helper that is just ending,
then removes the directory if the name starts with `vds4e-`, no running
helper holds the directory lock or uses the name, and the directory contains only
`bank0` with its lines. Otherwise the helper changes nothing and exits.

## Validation

- CTest: help output, rejection of an invalid line count, and recovery on an
  ordinary directory tree
  (`ctest --test-dir build/adapters/gpio-sim`).
- Real ABI: the signal scripts in [`tests/e2e/drdy/`](../../tests/e2e/drdy/README.md)
  use `gpiomon` and `gpioget`; `devices.sh` drives a line with `gpioset`. They are
  privileged and not part of the default CI.
