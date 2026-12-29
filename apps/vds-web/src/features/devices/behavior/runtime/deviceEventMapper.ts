import type { DomainEvent } from '../../../../types/events'
import type { FlowRuntimeStatus } from '../../../flows/types/flow'

export interface BehaviorRuntimeMap {
  stateNodeMap: Record<string, string>
  transitionEdgeMap: Record<string, string[]>
  pendingEdgeMap?: Record<string, string[]>
  initialState: string
}

export interface BehaviorRuntimeUpdate {
  statuses: Record<string, FlowRuntimeStatus>
  currentState?: string
}

export function transitionRuntimeKey(source: string, trigger: string, target: string) {
  return `${source}\u0000${trigger}\u0000${target}`
}

export function mapDeviceEvent(event: DomainEvent, map: BehaviorRuntimeMap): BehaviorRuntimeUpdate | null {
  if (event.payload.kind === 'device_reset') {
    const nodeId = map.stateNodeMap[map.initialState]
    return nodeId ? {
      currentState: map.initialState,
      statuses: {
        [nodeId]: 'reset',
        ...Object.fromEntries((map.pendingEdgeMap?.[map.initialState] ?? []).map((edgeId) => [edgeId, 'pending' as const])),
      },
    } : null
  }
  if (event.payload.kind !== 'state_transition') return null
  const targetNodeId = map.stateNodeMap[event.payload.to_state]
  // The event does not say which guard matched, so every candidate is marked.
  const edgeIds = map.transitionEdgeMap[transitionRuntimeKey(event.payload.from_state, event.payload.trigger, event.payload.to_state)] ?? []
  const succeeded = event.payload.result === 'success'
  const status: FlowRuntimeStatus = succeeded ? 'transitioned' : 'rejected'
  return {
    currentState: event.payload.to_state,
    statuses: {
      ...(targetNodeId ? { [targetNodeId]: succeeded ? 'active' : 'error' } : {}),
      ...(succeeded ? Object.fromEntries((map.pendingEdgeMap?.[event.payload.to_state] ?? []).map((pendingEdgeId) => [pendingEdgeId, 'pending' as const])) : {}),
      ...Object.fromEntries(edgeIds.map((edgeId) => [edgeId, status])),
    },
  }
}
