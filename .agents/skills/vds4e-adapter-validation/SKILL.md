---
name: vds4e-adapter-validation
description: Validate VDS4E Linux host adapters with real, unmodified tools (spidev_test, i2c-tools, libgpiod, stty, ip, ping, tcpdump) through the adapter, data plane and runtime, including the privileged end-to-end suites in tests/e2e/. Use only when the user explicitly asks for ABI, conformance, end-to-end or real-tool compatibility tests.
---

# VDS4E: Linux adapter validation

These tests are slow and privileged; [AGENTS.md](../../../AGENTS.md#test-execution-cadence) requires an explicit request. The required tools per bus are in [architecture §12.7](../../../VDS4E_ARCHITECTURE.md#127-compatibility-rule).

## Order

1. **Preconditions.** Read the adapter's README (`adapters/<name>/README.md`, "Requirements"). Report what is missing; do not work around it or change host configuration permanently.
2. **Inventory** before creating anything: existing `/dev/spidev*`, `/dev/i2c-*`, `/dev/gpiochip*`, interfaces, and the modules already loaded. Choose unused numbers. Run tools only against nodes this run created: `i2cdetect` or a write on a physical bus can disturb real hardware.
3. **Automated suites** ([tests/e2e/drdy](../../../tests/e2e/drdy/README.md)): `run-native.sh`, or `run-qemu.sh` when the host kernel lacks `gpio-sim` or CUSE or must not be touched. Keep the guest log.
   For node ownership, helper crashes, unload and server restarts of a root server, run `sudo tests/e2e/privileged.py`; it cleans up after itself and leaves the installed service alone.
4. **Fill the gaps by hand.** The suites do not cover SMBus block sizes, SPI modes other than 0, multi-line GPIO bias or debounce, UART framing errors, or Ethernet traffic other than ARP and ICMP Echo. Start the server (`./run.sh`), start the adapter as its README shows, and use the standard tools from the guide in `docs/guides/`. A gap worth checking twice belongs in `devices.sh`.
5. **Clean up** only what the run started: stop processes by PID, unload adapters, remove the interfaces and controllers it created, unload only modules it loaded.

## Known traps

- `/dev/cuse` can exist as a static node before the module is loaded. Check `/sys/class/misc/cuse`, not the node. Fake-host unit tests do not catch this class of error.
- `run-native.sh` builds as root: afterwards look for root-owned files under `build/` (`find build -user root`). To avoid them, run `build-binaries.sh` with `WORK` set as your own user first.
- Run as root, `HOME` decides which device store and adapter state are used. Use a scratch `HOME` for manual runs.
- libgpiod 1.x and 2.x have different command syntax; record the version.
- Depending on the address, `i2cdetect` probes with a read, which consumes a byte from a register device.
- `gpio-sim` synchronization is polled; very short level changes can be missed.
- A helper killed with `SIGKILL` leaves its configfs directory behind.

## Report

One row per check: bus, tool and version, command, expected, observed, PASS / FAIL / NOT RUN with the reason. A failure is an adapter or runtime defect: never add device knowledge to an adapter, and never swap the real tool for a VDS4E-specific one.
