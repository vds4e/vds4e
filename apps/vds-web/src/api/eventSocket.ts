import type { DomainEvent, EventConnectionStatus } from '../types/events'

interface SocketLike {
  onopen: ((event: Event) => void) | null
  onmessage: ((event: MessageEvent<string>) => void) | null
  onclose: ((event: CloseEvent) => void) | null
  onerror: ((event: Event) => void) | null
  close(): void
}

/** Tells that events after the cursor are missing, or that the event IDs restarted. */
export interface ResyncNotice {
  after_event_id: number
  /** First event that follows. */
  resume_event_id: number
  /** Only sent when the IDs restarted: the stream that `resume_event_id` belongs to. */
  stream_id?: string
}

/** The position of a client: an event ID only has a meaning within its stream. */
export interface EventCursor {
  lastEventId: number
  /** Empty until the server has named its stream. */
  streamId: string
}

/** A server that does not know stream IDs shows a restart only by an ID that is not above the cursor. */
export const idsRestarted = (notice: ResyncNotice) =>
  notice.stream_id !== undefined || notice.resume_event_id <= notice.after_event_id

interface EventStreamOptions {
  getCursor: () => EventCursor
  onEvent: (event: DomainEvent) => void
  onStatus: (status: EventConnectionStatus, attempt: number) => void
  onStreamId?: (streamId: string) => void
  onResyncRequired?: (notice: ResyncNotice) => void
  createSocket?: (url: string) => SocketLike
  schedule?: (callback: () => void, delayMs: number) => ReturnType<typeof setTimeout>
  cancelSchedule?: (timer: ReturnType<typeof setTimeout>) => void
  getLocation?: () => Pick<Location, 'protocol' | 'host'>
}

export interface EventStreamController {
  start: () => void
  stop: () => void
}

export function buildEventSocketUrl(cursor: EventCursor, location: Pick<Location, 'protocol' | 'host'>) {
  const configured = import.meta.env.VITE_WS_ROOT as string | undefined
  const root =
    configured ?? `${location.protocol === 'https:' ? 'wss:' : 'ws:'}//${location.host}/api/v1/events`
  const url = new URL(root)
  url.searchParams.set('after_event_id', String(cursor.lastEventId))
  url.searchParams.set('stream_id', cursor.streamId)
  return url.toString()
}

export function createEventStream(options: EventStreamOptions): EventStreamController {
  const createSocket: (url: string) => SocketLike =
    options.createSocket ?? ((url) => new WebSocket(url))
  const schedule = options.schedule ?? setTimeout
  const cancelSchedule = options.cancelSchedule ?? clearTimeout
  const getLocation = options.getLocation ?? (() => window.location)
  let socket: SocketLike | null = null
  let timer: ReturnType<typeof setTimeout> | null = null
  let stopped = true
  let attempt = 0

  const connect = () => {
    if (stopped) return
    options.onStatus(attempt === 0 ? 'connecting' : 'reconnecting', attempt)
    const currentSocket = createSocket(buildEventSocketUrl(options.getCursor(), getLocation()))
    socket = currentSocket
    currentSocket.onopen = () => {
      attempt = 0
      options.onStatus('connected', 0)
    }
    currentSocket.onmessage = (message: MessageEvent<string>) => {
      let payload: DomainEvent | DomainEvent[] | { resync_required: ResyncNotice } | { event_stream: { stream_id: string } }
      try {
        payload = JSON.parse(message.data) as typeof payload
      } catch (error) {
        console.warn('Ignored a malformed event stream message', error)
        return
      }
      if (!Array.isArray(payload) && 'event_stream' in payload) {
        options.onStreamId?.(payload.event_stream.stream_id)
        return
      }
      // Events are missing or their IDs restarted; the listener brings the views up to date.
      if (!Array.isArray(payload) && 'resync_required' in payload) {
        options.onResyncRequired?.(payload.resync_required)
        return
      }
      for (const event of Array.isArray(payload) ? payload : [payload]) options.onEvent(event)
    }
    currentSocket.onerror = () => currentSocket.close()
    currentSocket.onclose = () => {
      if (socket === currentSocket) socket = null
      if (stopped) return
      attempt += 1
      options.onStatus('reconnecting', attempt)
      const delay = Math.min(10_000, 500 * 2 ** (attempt - 1))
      timer = schedule(connect, delay)
    }
  }

  return {
    start: () => {
      if (!stopped) return
      stopped = false
      connect()
    },
    stop: () => {
      stopped = true
      if (timer !== null) cancelSchedule(timer)
      timer = null
      socket?.close()
      socket = null
      options.onStatus('disconnected', 0)
    },
  }
}
