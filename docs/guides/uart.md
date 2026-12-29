# UART: `/dev/pts/N`

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

The [UART PTY adapter](../../adapters/uart-pty/README.md) creates a standard
TTY endpoint. It belongs to you when you start the server yourself. With the
packaged service it belongs to the user who installed the package; see
[device-node permissions](spi.md#device-node-permissions). Create a UART adapter in the Web UI, attach
`generic-uart-responder`, and load it. Use the reported PTY slave path rather
than assuming its numeric suffix:

```shell
stty -F /dev/pts/7 115200 raw -echo
build/examples/uart_ping /dev/pts/7
# PONG
```

`build/examples/uart_ping` is produced by the root build. When only the example
is needed, run `make -C examples/generic-uart-embedded`.

The baud and framing settings are accepted through termios for application
compatibility; the runtime models a deterministic byte stream rather than
physical bit timing. What the device answers is described in the
[responder package](../../device-models/examples/generic-uart-responder/README.md).
