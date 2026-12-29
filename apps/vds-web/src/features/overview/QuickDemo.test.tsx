import { screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'

import { useRunStore } from '../../stores/runStore'
import { jsonResponse, renderRoute } from '../../test/render'
import { QuickDemo } from './QuickDemo'

afterEach(() => {
  useRunStore.getState().setActiveRunId(null)
  vi.unstubAllGlobals()
})

it('runs the identification demo without starting a Linux adapter', async () => {
  const id = 'bme280-identify-calibration'
  const requests: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    if (init?.method === 'POST') requests.push(url)
    if (url.endsWith('/scenarios')) return jsonResponse([{ id: 'erase' }, { id }])
    return jsonResponse({ run_id: 'example', scenario_id: id, status: url.endsWith('/run') ? 'queued' : 'passed' })
  }))
  renderRoute(<QuickDemo />)
  await userEvent.click(await screen.findByRole('button', { name: /Read the BME280/ }))
  expect(await screen.findByRole('status')).toHaveTextContent('Demo passed')
  expect(requests).toEqual(['/api/v1/scenarios/bme280-identify-calibration/run'])
  expect(useRunStore.getState().activeRunId).toBe('example')
})

it('offers the library instead of automatically choosing an arbitrary scenario', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => jsonResponse([{ id: 'erase' }])))
  renderRoute(<QuickDemo />)
  expect(await screen.findByRole('link', { name: /Quick start/ })).toHaveAttribute('href', '/device-library')
})
