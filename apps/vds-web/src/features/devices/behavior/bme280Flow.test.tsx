import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { bme280Device, bme280Flow, bme280Registers } from '../../../test/bme280'
import { jsonResponse, renderRoute } from '../../../test/render'
import { useEventStore } from '../../../stores/eventStore'
import type { DomainEvent } from '../../../types/events'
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

  it('compiles write-triggered and delayed transitions', () => {
    expect(validateBehaviorFlow(bme280Flow(), resources)).toEqual([])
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
})

it('compiles State → Timer → State into a transition of the first state', () => {
  const document = bme280Flow()
  const signal = (id: string, source: string, target: string) => ({ id, kind: 'device_behavior.signal', source, sourceHandle: 'out', target, targetHandle: 'in', data: {}, ui: {} })
  document.nodes.push({ id: 'timer', kind: 'device_behavior.timer', position: { x: 0, y: 0 }, data: { label: 'Timer', duration: 1, unit: 's' }, ui: {} })
  document.edges.push(signal('start', 'state-sleep', 'timer'), signal('finish', 'timer', 'state-normal'))

  const result = compileDeviceBehaviorFlow(document, resources)

  expect(result.errors).toEqual([])
  const { states } = result.document!.state_machine
  expect(states.sleep.transitions).toContainEqual({ event: 'signal:timer', target: 'normal' })
  expect(states.normal.transitions).not.toContainEqual(expect.objectContaining({ event: 'signal:timer' }))
  expect(result.document?.signal_graph).toMatchObject({ state_roots: { sleep: [{ target: 'timer', target_port: 'in' }] }, state_events: { timer: 'signal:timer' } })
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

  it('keeps everything else when one transition is edited', async () => {
    const fetchMock = await openEditor()
    useFlowStore.getState().updateEdgeData('converted-sleep', { delay_value: 20 })

    fireEvent.click(screen.getByRole('button', { name: 'Apply to device' }))

    await waitFor(() => expect(localFlowRepository.load('bosch-bme280-behavior')).not.toBeNull())
    const saved = localFlowRepository.load('bosch-bme280-behavior')!
    const expected = bme280Flow()
    expected.edges.find((edge) => edge.id === 'converted-sleep')!.data.delay_value = 20
    expect({ ...saved, flow: expected.flow }).toEqual(expected)
    expect(saved.flow).toMatchObject({ id: expected.flow.id, name: expected.flow.name, revision: 2 })
    const sent = fetchMock.mock.calls.find(([, init]) => init?.method === 'PUT')?.[1]?.body
    expect(JSON.parse(String(sent))).toEqual(saved)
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

    // A conversion takes 9.3 ms, so both transitions usually arrive together.
    useEventStore.getState().acceptEvents([transition(2, 'measuring', 'converted', 'sleep'), transition(3, 'sleep', 'measure', 'measuring'), transition(4, 'measuring', 'converted', 'sleep')])
    await waitFor(() => expect(useFlowStore.getState().runtimeStatuses).toMatchObject({
      'state-sleep': 'active', 'state-measuring': 'idle', 'sleep-forced-01': 'transitioned', 'sleep-normal': 'idle', 'converted-sleep': 'transitioned',
    }))
    expect(panel.getAllByText('sleep → measuring')).toHaveLength(2)
    expect(panel.getAllByText('measuring → sleep')).toHaveLength(2)
  })
})
