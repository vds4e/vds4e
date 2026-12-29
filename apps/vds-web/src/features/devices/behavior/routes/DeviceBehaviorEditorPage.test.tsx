import { screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { testDevice } from '../../../../test/fixtures'
import { jsonResponse, renderRoute } from '../../../../test/render'
import { localFlowRepository } from '../../../flows/serialization/localFlowRepository'
import type { FlowDocument } from '../../../flows/types/flow'
import { createDeviceBehaviorFlowDocument } from '../serialization/deviceBehaviorFlowDocument'
import { DeviceBehaviorEditorPage } from './DeviceBehaviorEditorPage'

const flowUrl = '/api/v1/devices/sensor/flow'

function installApi({ applied = false, reject = false, readOnlyAction = false } = {}) {
  let running = applied
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    if (url === flowUrl && init?.method === 'PUT') {
      if (reject) return jsonResponse({ code: 'invalid_device_flow', message: 'unknown register' }, { status: 400 })
      running = true
      return new Response(null, { status: 204 })
    }
    if (url === flowUrl && init?.method === 'DELETE') {
      running = false
      return new Response(null, { status: 204 })
    }
    if (url === flowUrl) {
      const flow = createDeviceBehaviorFlowDocument({ id: 'packaged', name: 'Packaged', deviceId: 'sensor' })
      if (readOnlyAction) flow.nodes[0].data.entry_actions = ['temp_msb', 'temp_lsb'].map((register) => ({ kind: 'set_register', register, value: '0x10' }))
      return jsonResponse(running ? { ...flow, metadata: { ...flow.metadata, applied: true } } : flow)
    }
    if (url === '/api/v1/devices') return jsonResponse([testDevice({ id: 'sensor', bus: 'spi', state: 'ready' })])
    if (url.endsWith('/registers')) return jsonResponse(['temp_msb', 'temp_lsb'].map((name, address) => ({ name, address, width_bits: 8, access: 'ro', value: 0 })))
    if (url.endsWith('/state')) return jsonResponse({ device_id: 'sensor', state: 'ready' })
    throw new Error(`Unexpected request ${init?.method ?? 'GET'} ${url}`)
  })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
  const sent = (method: string) => fetchMock.mock.calls.filter(([, init]) => init?.method === method)
  return { sent }
}

function openEditor() {
  renderRoute(<DeviceBehaviorEditorPage />, '/devices/sensor/flows/packaged', '/devices/:deviceId/flows/:flowId')
  return screen.findByRole('heading', { name: /Packaged/ })
}

describe('device behavior editor page', () => {
  afterEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('applies the edited flow to the device', async () => {
    const { sent } = installApi()
    await openEditor()
    expect(screen.queryByRole('button', { name: 'Restore packaged flow' })).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    expect(await screen.findByText(/sensor restarted with revision 1/)).toBeInTheDocument()
    const body = JSON.parse(String(sent('PUT')[0]?.[1]?.body)) as FlowDocument
    expect(body.flow.id).toBe('packaged')
    expect(localFlowRepository.load('packaged')).toEqual(body)
    expect(await screen.findByRole('button', { name: 'Restore packaged flow' })).toBeInTheDocument()
  })

  it('reports why the server refused a flow', async () => {
    installApi({ reject: true })
    await openEditor()

    await userEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    expect(await screen.findByText(/not applied: unknown register/)).toBeInTheDocument()
  })

  it('lists every error that blocks applying', async () => {
    const { sent } = installApi({ readOnlyAction: true })
    await openEditor()

    await userEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    const panel = within(await screen.findByRole('tabpanel', { name: 'Validate output' }))
    expect(await panel.findByText(/temp_msb is read-only.*Internal write/)).toBeInTheDocument()
    expect(panel.getByText(/temp_lsb is read-only/)).toBeInTheDocument()
    expect(screen.getByText(/temp_msb is read-only.*\+1 more under Problems/)).toBeInTheDocument()
    expect(sent('PUT')).toHaveLength(0)
  })

  it('restores the packaged flow after confirmation', async () => {
    const { sent } = installApi({ applied: true })
    await openEditor()

    await userEvent.click(await screen.findByRole('button', { name: 'Restore packaged flow' }))
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(sent('DELETE')).toHaveLength(0)
    await userEvent.click(screen.getByRole('button', { name: 'Restore packaged flow' }))
    await userEvent.click(screen.getByRole('button', { name: 'Restore' }))

    expect(await screen.findByText(/restarted with its packaged behavior/)).toBeInTheDocument()
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Restore packaged flow' })).not.toBeInTheDocument())
  })
})
