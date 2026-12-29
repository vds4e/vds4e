# Testing VDS4E

[Documentation](../README.md) · [Getting started](getting-started.md) · [Adapters](adapters.md) · [Device models](../device-models/README.md) · [Troubleshooting](troubleshooting.md)

VDS4E has several test layers because no single test proves both device-model
semantics and Linux ABI compatibility.

## Fast local checks

Run these from the repository root before handing off a change:

```shell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked

npm --prefix apps/vds-web ci
npm --prefix apps/vds-web run lint
npm --prefix apps/vds-web run typecheck
npm --prefix apps/vds-web run test:run
npm --prefix apps/vds-web run build
```

The Rust tests cover model parsing, register/state behavior, scheduling,
scenarios, event handling and server integration. The Web checks cover
TypeScript, linting, component behavior and production bundling.

## Documentation checks

```shell
python3 tools/docs/check_docs.py           # links, anchors, images, READMEs
python3 tools/docs/device_docs.py --check  # generated device tables
python3 -m unittest discover -s tools/docs
```

`check_docs.py` needs Python 3 only; `device_docs.py` also needs PyYAML. Both
exit with `0` when clean, `1` for findings and `2` when they cannot run.

## Native adapters and C examples

The regular GitHub workflow also builds the Linux adapters in normal and
ASan/UBSan configurations and runs their CTest suites. To exercise the complete
root build locally:

```shell
./configure
./build.sh
```

The root build includes the native adapters and bundled example applications.
Use focused CMake builds while developing one adapter; use the root build before
a release or when changes span multiple components.

## Configuration validation

Validate the repository example configuration with:

```shell
cargo run --locked -p vds-server -- \
  --config config/vds-server.yaml \
  --check-config
```

Device-package authors should also validate the package directly:

```shell
cargo run --locked -p vds-cli -- device-package validate ./path/to/package
```

## Real Linux ABI end-to-end tests

The privileged tests under `tests/e2e/drdy/` exercise actual Linux
userspace interfaces rather than a simulator-specific client.

The signal scripts cover these chains:

```text
SPI sensor -> signal router -> gpio-sim -> /dev/gpiochipN -> gpiomon
          -> /dev/spidevX.Y read -> read-clear -> falling GPIO edge

I2C sensor -> signal router -> gpio-sim -> /dev/gpiochipN -> gpiomon
          -> /dev/i2c-N read -> read-clear -> falling GPIO edge
```

`devices.sh` covers the bundled models without a topology: i2c-tools and the BME280
and AT24C256 programs on `/dev/i2c-N`, the upstream `spidev_test` and the MT25QL256
program on `/dev/spidevX.Y`, `gpioset`/`gpioget`, a UART PTY, and `ping` over a TAP
interface in a private network namespace.

The application side is unmodified: distribution tools, the upstream `spidev_test`
and the C programs in `examples/`.

Run directly on a suitable Linux host:

```shell
sudo -E env "PATH=$PATH" tests/e2e/drdy/run-native.sh
```

Or run the QEMU harness when the host kernel does not provide the required
CUSE/gpio-sim environment:

```shell
sudo -E env "PATH=$PATH" tests/e2e/drdy/run-qemu.sh
```

See [the E2E README](../../tests/e2e/drdy/README.md) for host requirements.

### Device access of a root server

```shell
sudo apt install gpiod spi-tools iputils-ping
sudo tests/e2e/privileged.py
```

The script builds the programs as your user and starts its own root server like
the packaged unit; an installed `vds4e` service is not used or stopped. It checks
for each bus that you can use the device without `sudo`, also 20 s after loading,
after `kill -9` of the helper and after a server restart, and that unloading
leaves nothing behind. Missing kernel modules or tools give `SKIP`; the group
checks need the `vds4e` group. Use `--bin-dir /usr/bin` to test the installed
programs instead of building.

## GitHub Actions policy

The normal **Build and Test** workflow runs automatically on pushes to
`main` and can also be started manually. Feature-branch pushes do not run the
normal workflow automatically; contributors are expected to run the relevant
local checks before the final main integration.

The privileged **Device ABI E2E** workflow is manual. It supports a hosted QEMU
target and a privileged self-hosted target.

Release tags are handled by the separate **Release Debian package** workflow.
A `v*` tag does not run the normal Build and Test workflow.

## What each layer proves

| Layer | Main purpose |
| --- | --- |
| Rust unit/integration tests | deterministic runtime and server semantics |
| Web tests | control-plane UI behavior and contracts |
| Native adapter CTests | adapter implementation and memory-safety checks |
| Root build | repository-wide build/install inputs are coherent |
| Real ABI E2E | normal Linux tools can traverse the complete host-adapter/runtime path |
| Release smoke install | the generated Debian package installs and exposes expected commands/files |

Passing the real ABI tests does not prove physical-controller timing, DMA,
interrupt latency, electrical behavior or target-board integration. Those
remain real-target/HIL concerns.
