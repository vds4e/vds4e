# 0017: Apply behavior flows to running devices

- Status: Accepted
- Date: 2026-12-29

## Context

The behavior editor saved a flow in the browser only. To run it, a user had to
export it, copy it into the package directory and restart the server. The editor
did not say so, and an edited flow seemed to have no effect.

## Decision

1. **`PUT /api/v1/devices/{id}/flow` runs a flow.** The server compiles it onto
   the packaged model, builds a new device and swaps it in the registry. The
   device restarts: registers, state and faults return to their reset values.
   Adapters keep running, because they address devices by ID.
2. **An invalid flow changes nothing.** The new device is built before the old
   one is replaced and before anything is stored.
3. **Applied flows are server state, not package content.** They are stored in
   `~/.vds4e/flows/<device-id>.json` (`VDS4E_FLOW_STATE`) and restored at start.
   `DELETE` on the same path returns to the packaged flow.
4. **A stored flow that no longer compiles does not stop the server.** It is
   logged and the packaged flow runs.
5. **Only the live server uses applied flows.** Scenario runs and `vds-cli` keep
   using packaged flows, so their results do not depend on the user's machine.

## Alternatives

- **Write into the package.** Rejected: packages can be read-only, an update
  replaces them, and a changed digest makes an installed package a modified one.
- **Swap the state machine inside the running device.** Rejected: register values
  and scheduled work of the old flow would leak into the new one.

## Consequences

- An edit is running one click later, without unloading adapters.
- A device can behave differently in the live server and in a scenario. The device
  page shows which flow is running.
- Flows of devices created through the API are not stored; those devices end with
  the server.
- To share a flow, export it into the package's behavior flow file.

## Migration impact

None. Without applied flows the server behaves as before.
