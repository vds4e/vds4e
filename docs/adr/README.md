# Architecture Decision Records

Create a new ADR by copying `template.md`. ADRs are numbered sequentially and
use a concise kebab-case title, for example:
`0003-use-a-simulator-clock.md`.

Accepted ADRs are immutable. If a decision changes, add a superseding ADR and
update `VDS4E_ARCHITECTURE.md` before implementing the change.

## Records

- [0001: Generic SPI first vertical slice](0001-generic-spi-first-vertical-slice.md)
- [0002: Introduce virtual clock before state machine](0002-introduce-virtual-clock-before-state-machine.md)
- [0003: Define fault evaluation and precedence](0003-define-fault-evaluation-and-precedence.md)
- [0004: Create runtime device instances](0004-create-runtime-device-instances-from-configured-models.md)
- [0005: Linux SPI preload v1](0005-linux-spi-preload-v1.md) — superseded by ADR 0009
- [0006: Manage host adapters](0006-manage-host-adapters-as-top-level-resources.md)
- [0007: Compile behavior flows into typed runtime graphs](0007-compile-device-behavior-flows-into-typed-runtime-graphs.md)
- [0008: Use kernel gpio-sim for libgpiod integration](0008-use-kernel-gpio-sim-for-libgpiod-integration.md)
- [0009: Retire the Linux SPI preload adapter](0009-retire-linux-spi-preload-adapter.md)
- [0010: Use PTY endpoints for UART integration](0010-use-pty-endpoints-for-uart.md)
- [0011: Connect devices through public signal ports](0011-connect-devices-through-public-signal-ports.md)
- [0012: Observe signal propagation and drive timers by deadline](0012-observe-signals-and-drive-timers-by-deadline.md)
- [0013: Measure scenario coverage against device models](0013-measure-scenario-coverage-against-device-models.md)
- [0014: Exercise I2C devices in scenarios with register faults](0014-exercise-i2c-devices-in-scenarios-with-register-faults.md)
- [0015: Distribute device packages as OCI artifacts](0015-distribute-device-packages-as-oci-artifacts.md)
- [0016: Run behavior flows on I2C devices](0016-run-behavior-flows-on-i2c-devices.md) — decision 2 superseded by ADR 0020
- [0017: Apply behavior flows to running devices](0017-apply-behavior-flows-to-running-devices.md)
- [0018: Let timing nodes start states](0018-let-timing-nodes-start-states.md)
- [0019: Run device events at their deadline](0019-run-device-events-at-their-deadline.md)
- [0020: Send events on I2C register writes](0020-send-events-on-i2c-register-writes.md)
- [0021: Expose VDS4E control plane and authoring workflows through MCP](0021-expose-vds4e-through-mcp.md)
