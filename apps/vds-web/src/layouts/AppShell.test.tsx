import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useEventStore } from '../stores/eventStore'
import { testDevice } from '../test/fixtures'
import { jsonResponse } from '../test/render'
import { AppShell } from './AppShell'

describe('AppShell', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input)
      if (url.endsWith('/health')) return jsonResponse({ status: 'ok' })
      if (url.endsWith('/clock')) return jsonResponse({ virtual_time_ns: 1_500_000 })
      if (url.endsWith('/adapters')) return jsonResponse([{ id: 'spi0', name: 'SPI 0', bus_type: 'spi', driver: 'cuse', state: 'unloaded', readiness: 'ready', bus_number: 0, bindings: [{ device_id: 'flash', endpoint: 0, device_path: '/dev/spidev0.0' }], daemon_pids: [] }])
      if (url.endsWith('/devices')) return jsonResponse([testDevice({ id: 'flash', bus: 'spi', state: 'ready' })])
      if (url.endsWith('/faults')) return jsonResponse([])
      if (url.endsWith('/telemetry/buses')) return jsonResponse({ generated_at_wall_ns: 0, window_seconds: 60, buses: [] })
      return jsonResponse({})
    }))
  })
  afterEach(() => {
    useEventStore.getState().reset()
    vi.unstubAllGlobals()
  })

  it('renders one navigation rail and a status bar without placeholder chrome', async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={['/']}>
          <Routes><Route element={<AppShell />}><Route element={<p>home</p>} index /></Route></Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    )

    expect(screen.getAllByRole('navigation')).toHaveLength(1)
    const nav = screen.getByRole('navigation', { name: 'Primary navigation' })
    for (const label of ['Overview', 'Adapters', 'Devices', 'Scenarios', 'Transactions', 'Logic Analyzer', 'Event Log', 'Device Library']) {
      expect(within(nav).getByRole('link', { name: new RegExp(label) })).toBeInTheDocument()
    }
    expect(screen.queryByText(/Pro\+|Account/)).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Notifications' })).not.toBeInTheDocument()

    const summary = screen.getByRole('banner', { name: 'Simulator summary' })
    expect(await within(summary).findByText('Server connected')).toBeInTheDocument()
    expect(await within(summary).findByText('1')).toBeInTheDocument()
    expect(within(summary).getByText('Connected').parentElement).toHaveTextContent('Connected0')
    expect(within(summary).queryByText('Virtual time')).not.toBeInTheDocument()
    const performance = within(summary).getByRole('button', { name: 'Performance' })
    await userEvent.click(performance)
    expect(await within(summary).findByText('1.500 ms')).toBeInTheDocument()
    await userEvent.keyboard('{Escape}')
    expect(performance).toHaveAttribute('aria-expanded', 'false')
    await userEvent.click(screen.getByRole('button', { name: 'Settings' }))
    const settings = screen.getByRole('dialog', { name: 'Settings' })
    await userEvent.click(within(settings).getByRole('button', { name: 'Light' }))
    expect(document.documentElement.dataset.theme).toBe('light')
    await userEvent.keyboard('{Escape}')

    const status = screen.getByRole('contentinfo', { name: 'Simulator status' })
    expect(await within(status).findByRole('link', { name: '0 errors, 2 warnings' })).toBeInTheDocument()
    expect(within(status).getByText(/^VDS4E v\d/)).toBeInTheDocument()
  })

  it('returns the focus to the page when the event drawer closes', async () => {
    const user = userEvent.setup()
    useEventStore.getState().acceptEvent({
      event_id: 5, event_type: 'device_reset', timestamp_virtual_ns: 0, timestamp_wall_ns: 0, device_id: 'flash',
      payload: { kind: 'device_reset', result: 'success' },
    })
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={['/']}>
          <Routes><Route element={<AppShell />}><Route element={<button onClick={() => useEventStore.getState().selectEvent(5)} type="button">Row</button>} index /></Route></Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    )

    const row = screen.getByRole('button', { name: 'Row' })
    await user.click(row)
    expect(row).toHaveFocus()
    screen.getByRole('button', { name: 'Close event detail' }).focus()
    await user.keyboard('{Escape}')
    expect(screen.queryByRole('complementary', { name: 'Event detail' })).not.toBeInTheDocument()
    expect(row).toHaveFocus()
  })

  it('surfaces a dismissible resync banner when the event stream falls behind', async () => {
    const user = userEvent.setup()
    useEventStore.getState().markResyncRequired()
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={['/']}>
          <Routes><Route element={<AppShell />}><Route element={<p>home</p>} index /></Route></Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    )

    const alert = screen.getByRole('alert')
    expect(alert).toHaveTextContent(/Event stream fell behind/)
    await user.click(within(alert).getByRole('button', { name: 'Dismiss resync notice' }))
    expect(screen.queryByText(/Event stream fell behind/)).not.toBeInTheDocument()
  })
})
