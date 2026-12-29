import { create } from 'zustand'

import type { DomainEvent, EventConnectionStatus } from '../types/events'

const MAX_EVENTS = 5_000

interface EventState {
  events: DomainEvent[]
  lastEventId: number
  /** The server's ID sequence that `lastEventId` belongs to; empty when unknown. */
  streamId: string
  connectionStatus: EventConnectionStatus
  reconnectAttempt: number
  selectedEventId: number | null
  resyncRequired: boolean
  resyncCount: number
  /** How often the event IDs restarted; IDs remembered before that are void. */
  restartCount: number
  acceptEvent: (event: DomainEvent) => void
  acceptEvents: (events: DomainEvent[]) => void
  setConnection: (status: EventConnectionStatus, reconnectAttempt?: number) => void
  selectEvent: (eventId: number | null) => void
  setStreamId: (streamId: string) => void
  /** Forgets all events, because the server counts from `resumeEventId` in another stream. */
  restartEvents: (resumeEventId: number, streamId?: string) => void
  markResyncRequired: () => void
  clearResyncRequired: () => void
  reset: () => void
}

const initialState = {
  events: [] as DomainEvent[],
  lastEventId: 0,
  streamId: '',
  connectionStatus: 'disconnected' as EventConnectionStatus,
  reconnectAttempt: 0,
  selectedEventId: null as number | null,
  resyncRequired: false,
  resyncCount: 0,
  restartCount: 0,
}

/** No live stream right now; before the first event there is nothing to show either. */
export const isStreamDown = (status: EventConnectionStatus) => status === 'disconnected' || status === 'reconnecting'

export const useEventStore = create<EventState>((set) => ({
  ...initialState,
  acceptEvent: (event) => useEventStore.getState().acceptEvents([event]),
  acceptEvents: (incoming) =>
    set((state) => {
      const accepted = incoming.filter((event) => event.event_id > state.lastEventId)
      if (accepted.length === 0) return state
      const combined = [...state.events, ...accepted]
      const events = combined.length > MAX_EVENTS ? combined.slice(-MAX_EVENTS) : combined
      return { events, lastEventId: accepted.at(-1)?.event_id ?? state.lastEventId }
    }),
  setConnection: (connectionStatus, reconnectAttempt = 0) =>
    set({ connectionStatus, reconnectAttempt }),
  selectEvent: (selectedEventId) => set({ selectedEventId }),
  setStreamId: (streamId) => set({ streamId }),
  restartEvents: (resumeEventId, streamId = '') =>
    set((state) => ({ events: [], lastEventId: resumeEventId - 1, streamId, selectedEventId: null, restartCount: state.restartCount + 1 })),
  markResyncRequired: () =>
    set((state) => ({ resyncRequired: true, resyncCount: state.resyncCount + 1 })),
  clearResyncRequired: () => set({ resyncRequired: false }),
  reset: () => set(initialState),
}))
