import type { Adapter } from '../types/api'

type AdapterAccess = Pick<Adapter, 'bus_type' | 'driver' | 'readiness'>

/** The kernel module whose absence keeps this adapter from loading, if that is the cause. */
export function missingKernelModule({ driver, readiness }: AdapterAccess): string | undefined {
  if (readiness !== 'authorization_required') return undefined
  const name = driver.toLowerCase()
  return name === 'cuse' || name === 'gpio-sim' ? name : undefined
}

/** Why an adapter that is not ready cannot load, and what to do about it. */
export function adapterAccessHint(adapter: AdapterAccess): string {
  if (adapter.readiness === 'unavailable') return `The ${adapter.driver} adapter program is not installed on this host`
  const module = missingKernelModule(adapter)
  if (module) return `sudo modprobe ${module}`
  if (adapter.bus_type === 'ethernet') return 'Creating a TAP interface needs /dev/net/tun and CAP_NET_ADMIN; loading asks for authorization'
  return 'The operating system must authorize this adapter'
}
