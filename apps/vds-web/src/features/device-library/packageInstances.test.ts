import { expect, it } from 'vitest'

import { testDevice } from '../../test/fixtures'
import type { Adapter } from '../../types/api'
import { buildPackageInstances } from './packageInstances'

it('groups devices by their source package, whatever their ID is', () => {
  const adapter: Adapter = {
    id: 'spi0', name: 'SPI 0', bus_type: 'spi', driver: 'cuse', state: 'loaded', readiness: 'ready', bus_number: 0,
    bindings: [{ device_id: 'boot-flash', endpoint: 0, device_path: '/dev/spidev0.0' }], daemon_pids: [],
  }
  const instances = buildPackageInstances([
    testDevice({ id: 'boot-flash', package_id: 'flash' }),
    testDevice({ id: 'data-flash', package_id: 'flash' }),
  ], [adapter])

  expect([...instances.keys()]).toEqual(['flash'])
  expect(instances.get('flash')?.map(({ device, nodePath, exposed }) => [device.id, nodePath, exposed])).toEqual([
    ['boot-flash', '/dev/spidev0.0', true],
    ['data-flash', undefined, false],
  ])
})
