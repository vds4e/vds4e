import type { Device } from '../types/api'

/** A complete device snapshot; name and package default to the ID. */
export function testDevice(overrides: Partial<Device> & Pick<Device, 'id'>): Device {
  return {
    name: overrides.id,
    model: 'generic-spi-command',
    package_id: overrides.id,
    bus: 'spi',
    state: 'ready',
    image_url: null,
    ...overrides,
  }
}
