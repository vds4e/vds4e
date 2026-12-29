import { screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'

import { testDevice } from '../../test/fixtures'
import { jsonResponse, renderRoute } from '../../test/render'
import { ScenarioLibraryPage } from './ScenarioLibraryPage'

afterEach(() => vi.unstubAllGlobals())

it('filters tests by device and provides direct links to drafts and the editor', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (String(input).endsWith('/devices')) return jsonResponse([testDevice({ id: 'flash' }), testDevice({ id: 'sensor' })])
    return jsonResponse([
      { id: 'demo', name: 'Read ID', device_ids: ['sensor'], steps: 2, timeout_ms: 20 },
      { id: 'erase', name: 'Erase flash', device_ids: ['flash'], steps: 3, timeout_ms: 30 },
    ])
  }))
  const user = userEvent.setup()
  renderRoute(<ScenarioLibraryPage />)
  await screen.findByRole('option', { name: 'sensor' })
  await user.selectOptions(screen.getByRole('combobox', { name: 'Filter by device' }), 'sensor')
  expect(await screen.findByRole('button', { name: 'Run Read ID' })).toBeEnabled()
  expect(screen.queryByText('Erase flash')).not.toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'View drafts' })).toHaveAttribute('href', '/devices/sensor/scenarios')
  expect(screen.getByRole('link', { name: 'Open Read ID in editor' })).toHaveAttribute('href', '/devices/sensor/scenarios/demo')
  await user.type(screen.getByRole('searchbox'), 'absent')
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  expect(screen.getByText('Erase flash')).toBeInTheDocument()
})
