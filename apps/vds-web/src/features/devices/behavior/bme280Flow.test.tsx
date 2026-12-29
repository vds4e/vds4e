import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { bme280Device, bme280Flow, bme280Registers } from '../../../test/bme280'
import { jsonResponse, renderRoute } from '../../../test/render'
import { useEventStore } from '../../../stores/eventStore'
import type { DomainEvent } from '../../../types/events'
import { deserializeFlowDocument, serializeFlowDocument } from '../../flows/serialization/flowDocument'
import { localFlowRepository } from '../../flows/serialization/localFlowRepository'
import { useFlowStore } from '../../flows/store/flowStore'
import { compileDeviceBehaviorFlow } from './compiler/compileDeviceBehaviorFlow'
import { DeviceBehaviorEditorPage } from './routes/DeviceBehaviorEditorPage'
import { useBehaviorRuntimeStore } from './runtime/behaviorRuntimeStore'
import { validateBehaviorFlow } from './validation/behaviorFlowValidator'

const resources = { devices: [bme280Device], registers: bme280Registers }

function transition(event_id: number, from_state: string, trigger: string, to_state: string): DomainEvent {
  return { event_id, event_type: 'state_transition', timestamp_virtual_ns: event_id, timestamp_wall_ns: event_id, device_id: 'bosch-bme280', payload: { kind: 'state_transition', from_state, to_state, trigger, result: 'success' } }
}

describe('packaged BME280 flow', () => {
  it('has no problems', () => {
    expect(validateBehaviorFlow(bme280Flow(), resources)).toEqual([])
  })

  it('compiles write-triggered and delayed transitions', () => {
    const result = compileDeviceBehaviorFlow(bme280Flow(), resources)

    expect(result.errors).toEqual([])
    expect(result.warnings).toEqual([])
    const mode = (equals: number) => ({ register: { name: 'ctrl_meas', equals, mask: 3 } })
    const measuring = (value: number) => [{ set_register: { name: 'status', value, mask: 8 } }]
    expect(result.document).toEqual({
      state_machine: {
        initial_state: 'sleep',
        states: {
          sleep: {
            entry_actions: [{ set_register: { name: 'ctrl_meas', value: 0, mask: 3 } }],
            transitions: [
              { event: 'measure', target: 'measuring', guard: mode(1) },
              { event: 'measure', target: 'measuring', guard: mode(2) },
              { event: 'measure', target: 'normal', guard: mode(3) },
            ],
          },
          measuring: {
            entry_actions: measuring(8),
            exit_actions: measuring(0),
            // The guarded transition comes first; its event is the delayed one.
            transitions: [{ event: 'converted', target: 'normal', guard: mode(3) }, { event: 'converted', target: 'sleep' }],
            delayed_events: [{ event: 'converted', delay_us: 9300 }],
          },
          normal: {
            transitions: [
              { event: 'measure', target: 'measuring', guard: mode(1) },
              { event: 'measure', target: 'measuring', guard: mode(2) },
              { event: 'measure', target: 'sleep', guard: mode(0) },
            ],
          },
        },
      },
    })
  })

  it('still warns about an event that nothing sends', () => {
    const neverSent = (document = bme280Flow()) => validateBehaviorFlow(document, resources)
      .filter((issue) => issue.ruleId === 'behavior-event-never-sent').map((issue) => issue.edgeId)
    const misspelled = bme280Flow()
    misspelled.edges.find((edge) => edge.id === 'converted-normal')!.data.trigger = 'convertd'
    expect(neverSent(misspelled)).toEqual(['converted-normal'])

    const unscheduled = bme280Flow()
    unscheduled.edges.find((edge) => edge.id === 'converted-sleep')!.data.delay_value = null
    expect(neverSent(unscheduled)).toEqual(['converted-normal', 'converted-sleep'])

    // The event is scheduled while measuring only.
    const otherState = bme280Flow()
    Object.assign(otherState.edges.find((edge) => edge.id === 'normal-sleep')!.data, { trigger_type: 'event', trigger: 'converted' })
    expect(neverSent(otherState)).toEqual(['normal-sleep'])
  })

  it('warns about a register write event that no register declares', () => {
    const flow = bme280Flow()
    flow.edges.find((edge) => edge.id === 'sleep-normal')!.data.trigger = 'mesure'
    const unknown = (registers = bme280Registers) => validateBehaviorFlow(flow, { devices: [bme280Device], registers })
    expect(unknown()).toEqual([expect.objectContaining({
      ruleId: 'behavior-unknown-write-event', severity: 'warning', edgeId: 'sleep-normal', message: expect.stringContaining('Declared: measure.'),
    })])
    expect(unknown(bme280Registers.map((register) => ({ ...register, write_event: undefined }))).map((issue) => issue.edgeId)).toHaveLength(6)
    // Nothing is known before the registers are read.
    expect(validateBehaviorFlow(flow, { devices: [bme280Device] })).toEqual([])
  })

  it('round trips through export and import', () => {
    expect(deserializeFlowDocument(serializeFlowDocument(bme280Flow()))).toEqual(bme280Flow())
  })
})

describe('BME280 flow in the editor', () => {
  let state: string

  beforeEach(() => {
    state = 'sleep'
    useEventStore.setState(useEventStore.getInitialState())
    useBehaviorRuntimeStore.getState().clear()
    vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} })
  })
  afterEach(() => {
    localStorage.clear()
    vi.unstubAllGlobals()
  })

  async function openEditor() {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input)
      if (url === '/api/v1/devices/bosch-bme280/flow') return init?.method === 'PUT' ? new Response(null, { status: 204 }) : jsonResponse(bme280Flow())
      if (url === '/api/v1/devices') return jsonResponse([bme280Device])
      if (url.endsWith('/registers')) return jsonResponse(bme280Registers)
      if (url.endsWith('/state')) return jsonResponse({ device_id: 'bosch-bme280', state })
      throw new Error(`Unexpected request ${init?.method ?? 'GET'} ${url}`)
    })
    vi.stubGlobal('fetch', fetchMock)
    renderRoute(<DeviceBehaviorEditorPage />, '/devices/bosch-bme280/flows/bosch-bme280-behavior', '/devices/:deviceId/flows/:flowId')
    await screen.findByRole('heading', { name: /Bosch BME280/ })
    return fetchMock
  }

  it('opens, saves and applies the flow without losing data', async () => {
    const fetchMock = await openEditor()
    for (const name of ['sleep', 'measuring', 'normal']) expect((await screen.findAllByText(name)).length).toBeGreaterThan(0)

    await userEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    expect(await screen.findByText(/bosch-bme280 restarted with revision 1/)).toBeInTheDocument()
    expect(localFlowRepository.load('bosch-bme280-behavior')).toEqual(bme280Flow())
    const sent = fetchMock.mock.calls.find(([, init]) => init?.method === 'PUT')?.[1]?.body
    expect(JSON.parse(String(sent))).toEqual(bme280Flow())
  })

  it('keeps everything else when one transition is edited', async () => {
    await openEditor()
    useFlowStore.getState().updateEdgeData('converted-sleep', { delay_value: 20 })

    fireEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    await waitFor(() => expect(localFlowRepository.load('bosch-bme280-behavior')).not.toBeNull())
    const saved = localFlowRepository.load('bosch-bme280-behavior')!
    const expected = bme280Flow()
    expected.edges.find((edge) => edge.id === 'converted-sleep')!.data.delay_value = 20
    expect({ ...saved, flow: expected.flow }).toEqual(expected)
    expect(saved.flow).toMatchObject({ id: expected.flow.id, name: expected.flow.name, revision: 2 })
  })

  it('suggests the events that registers declare for a command trigger', async () => {
    await openEditor()
    useFlowStore.getState().select([], ['sleep-forced-01'])
    const trigger = await screen.findByLabelText<HTMLInputElement>('Event identifier')
    await waitFor(() => expect([...(trigger.list?.options ?? [])].map((option) => option.value)).toEqual(['measure']))

    useFlowStore.getState().select([], ['converted-sleep'])
    await waitFor(() => expect(screen.getByLabelText('Event identifier')).toHaveValue('converted'))
    expect(screen.getByLabelText<HTMLInputElement>('Event identifier').list).toBeNull()
  })

  it('shows a write-triggered transition and the delayed one that follows', async () => {
    await openEditor()
    await userEvent.click(screen.getByRole('button', { name: /^Test/ }))
    const panel = within(await screen.findByLabelText('Runtime observation'))
    await waitFor(() => expect(useFlowStore.getState().runtimeStatuses['state-sleep']).toBe('active'))

    useEventStore.getState().acceptEvents([transition(1, 'sleep', 'measure', 'measuring')])
    await waitFor(() => expect(useFlowStore.getState().runtimeStatuses).toMatchObject({
      'state-sleep': 'idle', 'state-measuring': 'active', 'sleep-forced-01': 'transitioned', 'sleep-forced-10': 'transitioned', 'converted-sleep': 'pending',
    }))

    useEventStore.getState().acceptEvents([transition(2, 'measuring', 'converted', 'sleep')])
    await waitFor(() => expect(useFlowStore.getState().runtimeStatuses).toMatchObject({
      'state-sleep': 'active', 'state-measuring': 'idle', 'sleep-forced-01': 'idle', 'converted-sleep': 'transitioned',
    }))

    // A conversion takes 9.3 ms, so both transitions usually arrive together.
    useEventStore.getState().acceptEvents([transition(3, 'sleep', 'measure', 'measuring'), transition(4, 'measuring', 'converted', 'sleep')])
    await waitFor(() => expect(useFlowStore.getState().runtimeStatuses).toMatchObject({
      'state-sleep': 'active', 'state-measuring': 'idle', 'sleep-forced-01': 'transitioned', 'sleep-normal': 'idle', 'converted-sleep': 'transitioned',
    }))
    expect(panel.getAllByText('sleep → measuring')).toHaveLength(2)
    expect(panel.getAllByText('measuring → sleep')).toHaveLength(2)
  })
})
