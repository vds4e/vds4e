import type { Device } from '../types/api'

/** Display names by device ID. Instances of one package share a name, so those also show their ID. */
export function deviceLabels(devices: Device[] | undefined) {
  const uses = new Map<string, number>()
  for (const device of devices ?? []) uses.set(device.name, (uses.get(device.name) ?? 0) + 1)
  return new Map((devices ?? []).map((device) => [
    device.id,
    uses.get(device.name) === 1 ? device.name : `${device.name} (${device.id})`,
  ]))
}
