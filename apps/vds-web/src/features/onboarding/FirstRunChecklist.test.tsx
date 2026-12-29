import { screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useEventStore } from '../../stores/eventStore'
import { useSessionTransactions } from '../../hooks/useSessionTransactions'
import { testDevice } from '../../test/fixtures'
import { jsonResponse, renderRoute } from '../../test/render'
import type { Adapter, Device } from '../../types/api'
import { FirstRunChecklist, FirstRunReopenButton } from './FirstRunChecklist'
import { FIRST_RUN_DISMISSED_KEY } from './firstRunStorage'
import { useFirstRunChecklist } from './useFirstRunChecklist'

function ChecklistHarness() {
  const transactions = useSessionTransactions()
  const firstRun = useFirstRunChecklist(transactions)
  return (
    <div>
      {!firstRun.visible && <FirstRunReopenButton onReopen={firstRun.reopen} summary={firstRun.summary} />}
      {firstRun.visible && <FirstRunChecklist onDismiss={firstRun.dismiss} summary={firstRun.summary} />}
    </div>
  )
}

const spiLoaded: Adapter = {
  id: 'spi0',
  name: 'SPI 0',
  bus_type: 'spi',
  driver: 'cuse',
  state: 'loaded',
  readiness: 'ready',
  bus_number: 0,
  device_path: '/dev/spidev0.*',
  bindings: [{ device_id: 'micron-mt25ql256aba8esf-0sit', endpoint: 0, device_path: '/dev/spidev0.0' }],
  daemon_pids: [42],
}

const uartLoaded: Adapter = {
  id: 'uart0',
  name: 'UART 0',
  bus_type: 'uart',
  driver: 'pty',
  state: 'loaded',
  readiness: 'ready',
  bus_number: 0,
  device_path: '/dev/pts/11',
  bindings: [{ device_id: 'generic-uart-responder', endpoint: 0, device_path: '/dev/pts/11' }],
  daemon_pids: [43],
}

const defaultDevices: Device[] = [
  testDevice({ id: 'micron-mt25ql256aba8esf-0sit', bus: 'spi', state: 'ready', name: 'Micron MT25QL256' }),
  testDevice({ id: 'generic-uart-responder', bus: 'uart', state: null, name: 'Generic UART Responder' }),
]

function stubApi({
  healthOk = true,
  adapters = [spiLoaded],
  devices = defaultDevices,
  onLoadAdapter,
}: {
  healthOk?: boolean
  adapters?: Adapter[]
  devices?: Device[]
  onLoadAdapter?: (id: string) => Adapter
} = {}) {
  let currentAdapters = adapters
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    if (url.endsWith('/health')) {
      return healthOk ? jsonResponse({ status: 'ok' }) : new Response('down', { status: 503 })
    }
    if (init?.method === 'POST' && /\/adapters\/[^/]+\/load$/.test(url)) {
      const id = decodeURIComponent(url.split('/').at(-2) ?? '')
      const updated = onLoadAdapter
        ? onLoadAdapter(id)
        : { ...(currentAdapters.find((adapter) => adapter.id === id) ?? spiLoaded), state: 'loaded' as const }
      currentAdapters = currentAdapters.map((adapter) => adapter.id === id ? updated : adapter)
      return jsonResponse(updated)
    }
    if (url.endsWith('/adapters')) {
      return healthOk ? jsonResponse(currentAdapters) : new Response('down', { status: 503 })
    }
    if (url.endsWith('/devices')) {
      return healthOk ? jsonResponse(devices) : new Response('down', { status: 503 })
    }
    if (url.endsWith('/telemetry/buses')) {
      return healthOk ? jsonResponse({ generated_at_wall_ns: 0, window_seconds: 60, buses: [] }) : new Response('down', { status: 503 })
    }
    if (url.endsWith('/scenarios')) {
      return healthOk
        ? jsonResponse([{ id: 'jedec', name: 'JEDEC', timeout_ms: 20, steps: 2, device_ids: ['micron-mt25ql256aba8esf-0sit'] }])
        : new Response('down', { status: 503 })
    }
    return jsonResponse({})
  }))
}

describe('FirstRunChecklist', () => {
  beforeEach(() => {
    window.localStorage.clear()
    useEventStore.getState().setConnection('connected')
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    window.localStorage.clear()
  })

  it('shows live steps, real device-node example command, and allows switching target nodes', async () => {
    const user = userEvent.setup()
    stubApi({ adapters: [spiLoaded, uartLoaded] })
    renderRoute(<ChecklistHarness />)

    const region = await screen.findByRole('region', { name: 'Getting started' })
    expect(await within(region).findByText('3 of 4 complete')).toBeInTheDocument()
    expect(within(region).getByText(/Server online · event stream connected/)).toBeInTheDocument()
    expect(within(region).getByText(/2 active: Micron MT25QL256, Generic UART Responder/)).toBeInTheDocument()
    expect(within(region).getByText(/mt25ql256_tool -d \/dev\/spidev0\.0 id/)).toBeInTheDocument()

    await user.click(within(region).getByText('Linux setup checklist'))
    const select = within(region).getByLabelText('Example target device node')
    await user.selectOptions(select, 'uart0:generic-uart-responder')
    expect(within(region).getByText(/uart_ping \/dev\/pts\/11/)).toBeInTheDocument()
  })

  it('persists dismissal in localStorage across remounts and can be reopened', async () => {
    const user = userEvent.setup()
    stubApi({ adapters: [spiLoaded] })
    const first = renderRoute(<ChecklistHarness />)

    const region = await screen.findByRole('region', { name: 'Getting started' })
    await within(region).findByText('3 of 4 complete')

    await user.click(within(region).getByRole('button', { name: 'Dismiss Getting started' }))
    expect(screen.queryByRole('region', { name: 'Getting started' })).not.toBeInTheDocument()
    expect(window.localStorage.getItem(FIRST_RUN_DISMISSED_KEY)).toBe('1')
    expect(screen.getByRole('button', { name: /Open Getting started/ })).toBeInTheDocument()

    first.unmount()

    renderRoute(<ChecklistHarness />)
    expect(screen.queryByRole('region', { name: 'Getting started' })).not.toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: /Open Getting started/ }))
    expect(await screen.findByRole('region', { name: 'Getting started' })).toBeInTheDocument()
    expect(window.localStorage.getItem(FIRST_RUN_DISMISSED_KEY)).toBeNull()
  })

  it('hides by default when all 4 steps are complete and remains reopenable', async () => {
    const user = userEvent.setup()
    const wall = Date.now() * 1_000_000
    useEventStore.getState().acceptEvents([
      { event_id: 1, event_type: 'transaction_started', timestamp_virtual_ns: 1_000, timestamp_wall_ns: wall, device_id: 'micron-mt25ql256aba8esf-0sit', payload: { kind: 'transaction_started', transaction_id: 1, request: [0x9f] } },
      { event_id: 2, event_type: 'transaction_completed', timestamp_virtual_ns: 2_000, timestamp_wall_ns: wall + 50_000, device_id: 'micron-mt25ql256aba8esf-0sit', payload: { kind: 'transaction_completed', transaction_id: 1, response: [0x20, 0xba, 0x19], result: 'success', error_code: null } },
    ])
    stubApi({ adapters: [spiLoaded] })
    renderRoute(<ChecklistHarness />)

    const reopenButton = await screen.findByRole('button', { name: 'Open Getting started (4 of 4 complete)' })
    expect(screen.queryByRole('region', { name: 'Getting started' })).not.toBeInTheDocument()
    expect(window.localStorage.getItem(FIRST_RUN_DISMISSED_KEY)).toBe('1')

    await user.click(reopenButton)
    const region = await screen.findByRole('region', { name: 'Getting started' })
    expect(within(region).getByText('4 of 4 complete')).toBeInTheDocument()
    expect(within(region).getByText('1 transaction observed')).toBeInTheDocument()
  })

  it('loads a ready bound adapter inline and reveals its device-node example command', async () => {
    const user = userEvent.setup()
    stubApi({ adapters: [{ ...spiLoaded, state: 'unloaded', readiness: 'ready' }] })
    renderRoute(<ChecklistHarness />)

    const region = await screen.findByRole('region', { name: 'Getting started' })
    expect(await within(region).findByText('./examples/run_all.sh')).toBeInTheDocument()

    await user.click(within(region).getByText('Linux setup checklist'))
    await user.click(within(region).getByRole('button', { name: 'Start spi0' }))
    expect(await within(region).findByText(/mt25ql256_tool -d \/dev\/spidev0\.0 id/)).toBeInTheDocument()
  })

  it('shows unknown states honestly when the server is unreachable or no adapters are configured', async () => {
    useEventStore.getState().setConnection('disconnected')
    stubApi({ healthOk: false })
    const unreachable = renderRoute(<ChecklistHarness />)

    // The checklist waits for useHealth(), which retries once (~1 s) before failing.
    const region = await screen.findByRole('region', { name: 'Getting started' }, { timeout: 3_000 })
    expect(await within(region).findByText('Server is not responding')).toBeInTheDocument()
    expect(within(region).getByText('./run.sh')).toBeInTheDocument()
    expect(within(region).getByText('Active devices unknown')).toBeInTheDocument()
    expect(within(region).getByText('Adapter status unknown')).toBeInTheDocument()
    unreachable.unmount()

    useEventStore.getState().setConnection('connected')
    stubApi({ healthOk: true, adapters: [], devices: [] })
    renderRoute(<ChecklistHarness />)

    const emptyRegion = await screen.findByRole('region', { name: 'Getting started' })
    expect(await within(emptyRegion).findByText(/No adapters configured/)).toBeInTheDocument()
  })
})
