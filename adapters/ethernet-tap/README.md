# Ethernet adapter: `ethernet-tap`

[Documentation](../../docs/README.md) · [Getting started](../../docs/guides/getting-started.md) · [Adapters](../../docs/guides/adapters.md) · [Device models](../../docs/device-models/README.md) · [Troubleshooting](../../docs/guides/troubleshooting.md)

## Purpose

`vds4e-ethernet-tap` creates a TAP interface `vdsN` so that applications reach a
virtual device through the normal Linux network stack.

## Architecture

The helper (`main.c`) connects to the data plane, creates a transient TAP
interface, sends each frame to one runtime device and writes the reply frame, if
any, back. It interprets no protocol.

## Requirements

- Linux with `/dev/net/tun`
- `CAP_NET_ADMIN` to create the interface

## Configuration

```sh
cmake -S adapters/ethernet-tap -B build/adapters/ethernet-tap
cmake --build build/adapters/ethernet-tap
```

| Option | Meaning |
| --- | --- |
| `--device-id ID` | runtime device ID (required) |
| `--socket PATH` | data-plane socket (required) |
| `--ifname NAME` | interface name |
| `--bus-number N` | use `vdsN` (0 to 9999) when `--ifname` is absent |
| `--parent-pid PID` | exit when that process exits |

## Endpoint examples

```sh
sudo build/adapters/ethernet-tap/vds4e-ethernet-tap \
  --device-id ethernet-icmp-host \
  --socket /tmp/vds4e.sock \
  --bus-number 0
```

The first stdout line is the interface name. The interface disappears when the
helper exits. If the name already exists, the helper waits about two seconds for
a previous helper to end and then refuses to start.

## Standard tool usage

```sh
ip link show vds0
sudo tcpdump -eni vds0
```

Address configuration and `ping` are described in the
[Ethernet guide](../../docs/guides/ethernet.md).

## Supported operations

Untagged Ethernet II frames in both directions, at most one reply per frame. What
is answered depends on the device: see
[`ethernet-icmp-host`](../../device-models/examples/ethernet-icmp-host/README.md).

## Unsupported operations

- Unsolicited frames from the device.
- Frames longer than 1518 bytes (rejected by the runtime).
- PHY registers, MDIO, link speed, offloads, DMA and timing.

## Troubleshooting

See [Troubleshooting](../../docs/guides/troubleshooting.md). A startup failure
usually means `/dev/net/tun` is unavailable or `CAP_NET_ADMIN` is missing.

## Validation

- CTest: usage message when arguments are missing
  (`ctest --test-dir build/adapters/ethernet-tap`).
- Real ABI: [`tests/e2e/drdy/devices.sh`](../../tests/e2e/drdy/devices.sh)
  creates a TAP interface in a private network namespace and pings the virtual host.
  It is privileged and not part of the default CI.
