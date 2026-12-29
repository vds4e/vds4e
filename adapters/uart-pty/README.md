# UART adapter: `uart-pty`

[Documentation](../../docs/README.md) · [Getting started](../../docs/guides/getting-started.md) · [Adapters](../../docs/guides/adapters.md) · [Device models](../../docs/device-models/README.md) · [Troubleshooting](../../docs/guides/troubleshooting.md)

## Purpose

`vds4e-uart-pty` creates a pseudoterminal whose slave (for example
`/dev/pts/7`) applications use as a serial port with `open`, `read`, `write` and
termios.

## Architecture

The helper (`main.c`) holds the PTY master, sends the bytes it reads to one
runtime device over the Unix socket, in chunks of up to 2048 bytes, and writes
the reply back. Request matching happens in the runtime.

## Requirements

- Linux with UNIX 98 pseudoterminals
- no elevated privileges

When the helper runs as root, it sets mode `0660` and an owner on the slave as
described in
[device-node permissions](../../docs/guides/spi.md#device-node-permissions).

## Configuration

```sh
cmake -S adapters/uart-pty -B build/adapters/uart-pty
cmake --build build/adapters/uart-pty
```

| Option | Meaning |
| --- | --- |
| `--device-id ID` | runtime device ID (required) |
| `--socket PATH` | data-plane socket (required) |
| `--parent-pid PID` | exit when that process exits |

## Endpoint examples

```sh
build/adapters/uart-pty/vds4e-uart-pty \
  --device-id generic-uart-responder \
  --socket /tmp/vds4e.sock
```

The first stdout line is the slave path. Its number is assigned by the kernel.

## Standard tool usage

```sh
stty -F /dev/pts/7 115200 raw -echo
```

See the [UART guide](../../docs/guides/uart.md).

## Supported operations

The Linux TTY interface of a PTY slave: reading, writing, polling and termios
configuration. Baud rate and framing settings are accepted and have no effect.

## Unsupported operations

- Bit timing, parity and framing errors, break signalling and modem-control
  lines.
- Kernel UART driver ioctls that a pseudoterminal does not implement.
- Reporting runtime errors to the application: they are logged by the helper and
  no reply is written.

## Troubleshooting

See [UART path changed](../../docs/guides/troubleshooting.md#uart-path-changed).

## Validation

- CTest: usage message when arguments are missing
  (`ctest --test-dir build/adapters/uart-pty`).
- Request matching is covered by the runtime unit tests in
  [`crates/vds-device-model/src/uart.rs`](../../crates/vds-device-model/src/uart.rs).
- Real ABI: [`tests/e2e/drdy/devices.sh`](../../tests/e2e/drdy/devices.sh)
  configures the PTY with `stty` and runs the `uart_ping` example on it. It is
  privileged and not part of the default CI.
