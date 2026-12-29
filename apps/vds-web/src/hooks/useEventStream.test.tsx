import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, renderHook } from '@testing-library/react'
import type { PropsWithChildren } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useEventStore } from '../stores/eventStore'
import type { DomainEvent } from '../types/events'
import { useEventStream } from './useEventStream'

const sockets: FakeSocket[] = []

class FakeSocket {
  onopen: (() => void) | null = null
  onmessage: ((message: { data: string }) => void) | null = null
  onclose: (() => void) | null = null
  onerror: (() => void) | null = null
  url: string
  constructor(url: string) {
    this.url = url
    sockets.push(this)
  }
  close() { this.onclose?.() }
  send(payload: unknown) { act(() => this.onmessage?.({ data: JSON.stringify(payload) })) }
}

const event = (event_id: number): DomainEvent => ({
  event_id, event_type: 'device_reset', timestamp_virtual_ns: event_id, timestamp_wall_ns: event_id, payload: { kind: 'device_reset', result: 'success' },
})
const notice = (after_event_id: number, resume_event_id: number, stream_id?: string) => ({ resync_required: { after_event_id, resume_event_id, stream_id } })
const hello = (stream_id: string) => ({ event_stream: { stream_id } })
const storedIds = () => useEventStore.getState().events.map((item) => item.event_id)
const flush = () => act(() => vi.advanceTimersByTime(60))

describe('event stream resync', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.stubGlobal('WebSocket', FakeSocket)
    sockets.length = 0
    useEventStore.getState().reset()
    const client = new QueryClient()
    renderHook(() => useEventStream(), {
      wrapper: ({ children }: PropsWithChildren) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
    })
    act(() => sockets[0].onopen?.())
    sockets[0].send([event(4_999), event(5_000)])
    flush()
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('starts over with a pending batch of old IDs after a server restart', () => {
    sockets[0].send([event(5_001)])
    sockets[0].send(notice(5_000, 1))
    flush()
    expect(useEventStore.getState().lastEventId).toBe(0)

    // The next batch gets its own full waiting time.
    sockets[0].send([event(1), event(2)])
    flush()
    expect(storedIds()).toEqual([1, 2])
  })

  it('keeps the events and the pending batch after a gap', () => {
    sockets[0].send([event(5_001)])
    sockets[0].send(notice(5_001, 6_000))
    sockets[0].send([event(6_000)])
    flush()
    expect(storedIds()).toEqual([4_999, 5_000, 5_001, 6_000])
    expect(useEventStore.getState()).toMatchObject({ resyncRequired: true, restartCount: 0 })
  })

  it('sends the stream it learned together with its cursor', () => {
    expect(sockets[0].url).toMatch(/after_event_id=0&stream_id=$/)
    sockets[0].send(hello('run-a'))
    act(() => sockets[0].close())
    act(() => vi.advanceTimersByTime(500))
    expect(sockets[1].url).toMatch(/after_event_id=5000&stream_id=run-a$/)
    sockets[1].send(hello('run-a'))
    // The replay may repeat an event that is already stored.
    sockets[1].send([event(5_000), event(5_001)])
    flush()
    expect(storedIds()).toEqual([4_999, 5_000, 5_001])
    expect(useEventStore.getState()).toMatchObject({ resyncRequired: false, restartCount: 0 })
  })

  it('starts over in another stream, also when its IDs are above the cursor', () => {
    sockets[0].send(hello('run-a'))
    sockets[0].send([event(5_001)])
    sockets[0].send(notice(5_000, 7_000, 'run-b'))
    expect(useEventStore.getState()).toMatchObject({ events: [], lastEventId: 6_999, streamId: 'run-b', resyncRequired: true, restartCount: 1 })
    sockets[0].send([event(7_000)])
    flush()
    expect(storedIds()).toEqual([7_000])
  })
})
