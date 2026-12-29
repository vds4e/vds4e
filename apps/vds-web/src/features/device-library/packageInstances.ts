import type { Adapter, AdapterBinding, Device } from '../../types/api'

export interface PackageInstance {
  device: Device
  adapter?: Adapter
  binding?: AdapterBinding
  /** Linux node the instance is reachable at, when bound to an adapter. */
  nodePath?: string
  /** True when the owning adapter is loaded and the node really exists. */
  exposed: boolean
}

/**
 * Runtime devices by the package they were created from, joined with their
 * adapter bindings so the library can show where a package is actually
 * reachable from Linux.
 */
export function buildPackageInstances(devices: Device[] = [], adapters: Adapter[] = []) {
  const bindings = new Map<string, { adapter: Adapter; binding: AdapterBinding }>()
  for (const adapter of adapters) {
    for (const binding of adapter.bindings) bindings.set(binding.device_id, { adapter, binding })
  }
  const instances = new Map<string, PackageInstance[]>()
  for (const device of devices) {
    const bound = bindings.get(device.id)
    const nodePath = bound
      ? (bound.adapter.bus_type === 'gpio' || bound.adapter.bus_type === 'uart' || bound.adapter.bus_type === 'ethernet') && bound.adapter.device_path
        ? bound.adapter.device_path
        : bound.binding.device_path
      : undefined
    instances.set(device.package_id, [...(instances.get(device.package_id) ?? []), {
      device,
      adapter: bound?.adapter,
      binding: bound?.binding,
      nodePath,
      exposed: bound?.adapter.state === 'loaded',
    }])
  }
  return instances
}
