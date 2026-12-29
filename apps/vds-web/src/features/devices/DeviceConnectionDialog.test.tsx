import { screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'

import { testDevice } from '../../test/fixtures'
import { jsonResponse, renderRoute } from '../../test/render'
import type { Adapter } from '../../types/api'
import { DeviceConnectionDialog } from './DeviceConnectionDialog'

afterEach(() => vi.unstubAllGlobals())

it('keeps a successful binding after a failed start and uses the actual address on retry', async () => {
  const device = testDevice({ id: 'sensor', package_id: 'bosch-bme280', bus: 'i2c' })
  let adapter: Adapter = {
    id: 'lab', name: 'Lab I²C', bus_type: 'i2c', driver: 'cuse', state: 'unloaded', readiness: 'ready', bus_number: 7,
    bindings: [{ device_id: 'other', endpoint: 0x76, device_path: '/dev/i2c-7' }], daemon_pids: [],
  }
  const mutations: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    if (init?.method !== 'POST') return jsonResponse([adapter])
    mutations.push(url)
    if (url.endsWith('/bindings')) {
      adapter = { ...adapter, bindings: [...adapter.bindings, { ...JSON.parse(String(init.body)), device_path: '/dev/i2c-7' }] }
    } else if (url.endsWith('/load') && adapter.readiness === 'ready') {
      adapter = { ...adapter, readiness: 'authorization_required' }
      return jsonResponse({ code: 'adapter_authorization_required', message: 'Permission required' }, { status: 403 })
    } else {
      adapter = { ...adapter, readiness: 'ready', state: 'loaded' }
    }
    return jsonResponse(adapter)
  }))

  const user = userEvent.setup()
  renderRoute(<DeviceConnectionDialog device={device} onView={vi.fn()} />)
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Linux adapter' }), 'lab')
  expect(screen.getByLabelText('I²C address')).toHaveValue('0x77')
  await user.click(screen.getByRole('button', { name: 'Connect and start' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Permission required')
  expect(screen.getByText('sudo modprobe cuse')).toBeInTheDocument()
  await user.click(screen.getByRole('button', { name: 'Start adapter' }))
  expect(await screen.findByText('i2cget -y 7 0x77 0xD0')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'Monitor traffic' })).toHaveAttribute('href', '/transactions?bus=i2c&device=sensor')
  expect(mutations).toEqual(['/api/v1/adapters/lab/bindings', '/api/v1/adapters/lab/load', '/api/v1/adapters/lab/load'])
})
