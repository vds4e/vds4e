import { create } from 'zustand'

import type { DomainEvent } from '../../../../types/events'
import type { FlowRuntimeStatus } from '../../../flows/types/flow'
import { mapDeviceEvent, type BehaviorRuntimeMap } from './deviceEventMapper'

interface BehaviorRuntimeState {
  deviceId: string
  map: BehaviorRuntimeMap
  currentState: string
  lastProcessedEventId: number
  restartCount: number
  /** False until the events recorded before observation started are applied. */
  live: boolean
  statuses: Record<string, FlowRuntimeStatus>
  configure: (deviceId: string, map: BehaviorRuntimeMap) => void
  hydrate: (state: string | undefined) => void
  /** `restartCount` tells how often the event IDs restarted. */
  applyEvents: (events: DomainEvent[], restartCount?: number) => void
  clear: () => void
}

const emptyMap: BehaviorRuntimeMap = { stateNodeMap: {}, transitionEdgeMap: {}, pendingEdgeMap: {}, initialState: '' }
const initial = { deviceId: '', map: emptyMap, currentState: '', lastProcessedEventId: 0, restartCount: 0, live: false, statuses: {} as Record<string, FlowRuntimeStatus> }

export const useBehaviorRuntimeStore = create<BehaviorRuntimeState>((set, get) => ({
  ...initial,
  configure: (deviceId, map) => set((state) => state.deviceId === deviceId && JSON.stringify(state.map) === JSON.stringify(map) ? state : { ...initial, deviceId, map }),
  hydrate: (currentState) => {
    // The event stream already showed how the device reached this state.
    if (!currentState || currentState === get().currentState) return
    const nodeId = get().map.stateNodeMap[currentState]
    set({ currentState, statuses: nodeId ? {
      [nodeId]: 'active',
      ...Object.fromEntries((get().map.pendingEdgeMap?.[currentState] ?? []).map((edgeId) => [edgeId, 'pending' as const])),
    } : {} })
  },
  applyEvents: (events, restartCount = 0) => {
    const state = get()
    if (!state.deviceId) return
    const startCursor = restartCount === state.restartCount ? state.lastProcessedEventId : 0
    let cursor = startCursor
    let statuses = { ...state.statuses }
    let currentState = state.currentState
    // A short state can begin and end within one batch; both transitions stay visible.
    let taken: Record<string, FlowRuntimeStatus> = {}
    const edgeIds = new Set(Object.values(state.map.transitionEdgeMap).flat())
    events.filter((event) => event.device_id === state.deviceId && event.event_id > cursor).sort((a, b) => a.event_id - b.event_id).forEach((event) => {
      const update = mapDeviceEvent(event, state.map)
      if (update) {
        statuses = {
          ...Object.fromEntries(Object.values(state.map.stateNodeMap).map((nodeId) => [nodeId, 'idle' as const])),
          ...Object.fromEntries([...edgeIds].map((edgeId) => [edgeId, 'idle' as const])),
          ...(state.live ? taken : {}),
          ...update.statuses,
        }
        currentState = update.currentState ?? currentState
        taken = Object.fromEntries(Object.entries(statuses).filter(([id, status]) => edgeIds.has(id) && (status === 'transitioned' || status === 'rejected')))
      }
      cursor = Math.max(cursor, event.event_id)
    })
    if (cursor !== startCursor) set({ lastProcessedEventId: cursor, restartCount, statuses, currentState, live: true })
    else if (!state.live || restartCount !== state.restartCount) set({ lastProcessedEventId: cursor, restartCount, live: true })
  },
  clear: () => set(initial),
}))
