# Troubleshooting

This guide covers common local-development and Linux-adapter failures.

## Check host readiness

Run `vds-cli doctor` from the project directory, or pass `--config PATH` to
select a server configuration. The report lists host checks, fixes, and
readiness for SPI, I2C, GPIO, UART, and Ethernet. Add `--json` for a
machine-readable report. Exit code 0 means the required checks passed, 1
means a required check blocked readiness, and 2 means invalid arguments.

Doctor uses the current user and environment. It does not start the server,
run adapter helpers, install packages, or request elevation. Bus readiness
reflects the prerequisites it could verify. For actual device behavior, use
the normal Linux tools after loading the adapter.

## Server configuration does not validate

Run the explicit config check first:

```shell
vds-server --config config/vds-server.yaml --check-config
```

When running from source:

```shell
cargo run --locked -p vds-server -- \
  --config config/vds-server.yaml \
  --check-config
```

Check package paths, topology paths and package/model IDs before debugging the
runtime. Device-package paths are validated and must remain within the package
contract.

## `/dev/spidevX.Y` or `/dev/i2c-N` does not appear

SPI and I²C endpoints use CUSE. Confirm the module and device are available:

```shell
lsmod | grep '^cuse'
ls -l /dev/cuse
```

Load CUSE when your host policy permits it:

```shell
sudo modprobe cuse
```

Then reload the VDS4E adapter and inspect its error/status in the control plane.
The helper requires sufficient privileges to create the endpoint.

## Permission denied opening a device node

Do not solve this by making the node world-writable. Check who owns the node and
which groups your session has:

```shell
ls -l /dev/spidev0.0
ls -l /dev/i2c-0
ls -l /dev/gpiochip0
id -nG
```

- **`root vds4e`**: the packaged service does not know your user, for example after
  an installation from a root shell. Put `VDS4E_DEVICE_UID=` with the output of
  `id -u` into `/etc/default/vds4e` and run `sudo systemctl restart vds4e`.
- **Another user and `vds4e`**: that user installed the package. Run
  `sudo usermod -aG vds4e "$USER"`, then log out and in again.
- **`root root`**: the helper found no `vds4e` group, or a release before the
  group created the node. Install the current package and run
  `sudo systemctl restart vds4e`.
- **Another group**: a udev rule of your host set it. Join that group or change
  the rule.

[Device-node permissions](spi.md#device-node-permissions) lists the owner for
each way to start the server.

## No `/dev/gpiochipX` appears

The GPIO adapter relies on kernel `gpio-sim` and configfs.

Check:

```shell
lsmod | grep '^gpio_sim'
mount | grep configfs
```

If supported by the host:

```shell
sudo modprobe gpio-sim
```

A helper that was killed leaves its device under
`/sys/kernel/config/gpio-sim/vds4e-*`. The next start with the same name removes
it. The helper refuses with `already exists and was left unchanged` when another
helper still runs with that name, or when the device has a layout VDS4E does not
create. Unload the other adapter, or remove the device yourself.

Do not assume the numeric `gpiochipX` suffix. Linux assigns it dynamically;
use the path reported by the adapter.

## `gpiomon` or `gpioget` syntax differs

libgpiod 1.x and 2.x command-line syntax differs. Check the installed tool:

```shell
gpiomon --version
gpiomon --help
```

The project E2E scripts target the syntax provided by their test environment.
For interactive use, follow the help text of the installed libgpiod version.

## UART path changed

UART adapters expose kernel-assigned PTYs such as `/dev/pts/7`. The number is
not stable between runs. Always use the slave path reported by the adapter.

## Web UI or API port is already in use

The development defaults are:

```text
Web UI:      127.0.0.1:4174
Control API: 127.0.0.1:8080
```

`ss -ltnp 'sport = :8080'` shows the program that holds a port. Stop it, or
choose other ports for the development workspace:

```shell
VDS_WEB_PORT=4200 VDS_CONTROL_PORT=8090 ./dev.sh
```

For an installed package:

```shell
vds4e --control-address 127.0.0.1:8090
```

For the systemd service, set `server.control_address` in
`/etc/vds4e/vds-server.yaml` and run `sudo systemctl restart vds4e`. The service
does not restart itself while the port is taken; `journalctl -u vds4e` names the
address.

Do not use a second port to run two servers at once: both would use the same
adapter state.

## Adapter state looks stale after a restart

Managed adapter configuration is persisted under
`~/.vds4e/adapters.json` by default. Logical bindings and load intent are
persisted; transient process IDs and kernel-assigned device paths are
rediscovered.

Set `VDS4E_ADAPTER_STATE` when you need an isolated state file for testing.

## A device package validates but will not execute

Package integrity validation and runtime support are different checks. The
package schema can describe bus families for which no executable runtime driver
exists yet.

Confirm that `spec.runtime.driver` is implemented by the current runtime and
that it matches the model's `device.model`. See the
[Device Package SDK](../development/device-package-sdk.md).

## Real ABI E2E cannot run on the host

The native E2E requires root, CUSE, gpio-sim, configfs and the corresponding
userspace tools. If the host kernel does not provide them, use the QEMU harness:

```shell
sudo -E env "PATH=$PATH" tests/e2e/drdy/run-qemu.sh
```

The manual GitHub **Device ABI E2E** workflow provides the same hosted-QEMU
path.

## Where to look next

For runtime design questions, see
[VDS4E_ARCHITECTURE.md](../../VDS4E_ARCHITECTURE.md). For adapter-specific
limitations, use the README inside the corresponding `adapters/*` directory.
