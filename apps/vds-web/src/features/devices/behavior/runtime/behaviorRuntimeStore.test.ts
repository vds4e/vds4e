import { expect, it } from 'vitest'

import type { DomainEvent } from '../../../../types/events'
import { useBehaviorRuntimeStore } from './behaviorRuntimeStore'

const event = (event_id: number, payload: DomainEvent['payload']): DomainEvent => ({ event_id, event_type: payload.kind, timestamp_virtual_ns: 5000, timestamp_wall_ns: 10, device_id: 'device-0', payload } as DomainEvent)

it('follows the device again after the event IDs restarted', () => {
  const store = useBehaviorRuntimeStore.getState()
  const ready = event(1, { kind: 'state_transition', from_state: 'resetting', to_state: 'ready', trigger: 'reset_complete', result: 'success' })
  store.configure('device-0', { initialState: 'resetting', stateNodeMap: { resetting: 'initial-resetting', ready: 'state-ready' }, transitionEdgeMap: {} })
  store.applyEvents([event(5_000, { kind: 'device_reset', result: 'success' })])
  store.applyEvents([ready])
  expect(useBehaviorRuntimeStore.getState().currentState).toBe('resetting')
  store.applyEvents([ready], 1)
  expect(useBehaviorRuntimeStore.getState()).toMatchObject({ currentState: 'ready', lastProcessedEventId: 1 })
})
