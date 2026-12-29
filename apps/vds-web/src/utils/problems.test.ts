import { describe, expect, it } from 'vitest'

import { testDevice } from '../test/fixtures'
import type { Adapter, BusTelemetry, Device, EventStoreHealth, Fault } from '../types/api'
import type { DomainEvent } from '../types/events'
import { collectProblems, countProblems } from './problems'

const adapter = (overrides: Partial<Adapter>): Adapter => ({
  id: 'spi0',
  name: 'SPI 0',
  bus_type: 'spi',
  driver: 'cuse',
  state: 'loaded',
  readiness: 'ready',
  bus_number: 0,
  bindings: [{ device_id: 'flash', endpoint: 0, device_path: '/dev/spidev0.0' }],
  daemon_pids: [],
  ...overrides,
})

const devices: Device[] = [
  testDevice({ id: 'flash', bus: 'spi', state: 'ready' }),
  testDevice({ id: 'eeprom', bus: 'i2c', state: 'error' }),
]

const failedTransaction = (eventId: number): DomainEvent => ({
  event_id: eventId,
  event_type: 'transaction_completed',
  timestamp_virtual_ns: eventId,
  timestamp_wall_ns: eventId,
  device_id: 'flash',
  payload: { kind: 'transaction_completed', transaction_id: eventId, response: [], result: 'failed', error_code: 'fault_timeout' },
})

describe('collectProblems', () => {
  it('reports a clean workspace as problem free', () => {
    const problems = collectProblems({ connectionStatus: 'connected', adapters: [adapter({})], devices: [devices[0]], events: [] })
    expect(problems).toEqual([])
  })

  it('derives adapter, device, fault, bus and event problems ordered by severity', () => {
    const fault: Fault = { id: 'timeout', device_id: 'flash', enabled: true, priority: 1, persistent: false, trigger: 'always', action: 'timeout' }
    const telemetry = {
      device_id: 'flash', bus_type: 'spi', health: 'degraded', transactions_total: 10, in_flight: 0,
      throughput: { tx_bytes_per_second: 0, rx_bytes_per_second: 0 },
      latency: { wall_avg_us: 0, wall_p95_us: 0, wall_max_us: 0, virtual_avg_ns: 0, virtual_p95_ns: 0, virtual_max_ns: 0 },
      errors: { count: 2, rate: 0.2, last_code: 'fault_timeout' }, retries: { count: 0 },
    } satisfies BusTelemetry
    const problems = collectProblems({
      connectionStatus: 'reconnecting',
      reconnectAttempt: 2,
      adapters: [
        adapter({ state: 'unloaded' }),
        adapter({ id: 'gpio0', bus_type: 'gpio', driver: 'gpio-sim', readiness: 'authorization_required', bindings: [] }),
      ],
      devices,
      faults: [fault],
      telemetry: [telemetry],
      events: [failedTransaction(1), failedTransaction(2)],
    })

    expect(problems.map((problem) => problem.id)).toEqual([
      'device-error-eeprom',
      'events-flash',
      'event-stream',
      'adapter-unloaded-spi0',
      'adapter-auth-gpio0',
      'fault-timeout',
      'bus-flash',
      'adapter-empty-gpio0',
      'device-unbound-eeprom',
    ])
    expect(problems.find((problem) => problem.id === 'events-flash')?.message).toBe('2 error events in session')
    expect(problems.find((problem) => problem.id === 'adapter-auth-gpio0')?.detail).toBe('sudo modprobe gpio-sim')
    expect(countProblems(problems)).toEqual({ errors: 2, warnings: 5 })
  })

  it('reports an adapter that the server still loads as waiting', () => {
    const problems = (overrides: Partial<Adapter>) => collectProblems({ connectionStatus: 'connected', adapters: [adapter({ state: 'unloaded', ...overrides })], events: [] })
    expect(problems({ restore_pending: true })).toEqual([expect.objectContaining({ id: 'adapter-waiting-spi0', severity: 'info', message: 'Adapter is waiting to load' })])
    expect(problems({ restore_pending: false })).toEqual([expect.objectContaining({ id: 'adapter-unloaded-spi0', severity: 'warning' })])
  })

  it('reports events that the event store lost', () => {
    const problems = (eventStore: Partial<EventStoreHealth>) => collectProblems({
      connectionStatus: 'connected', events: [], eventStore: { enabled: true, degraded: false, dropped_events: 0, failed_batches: 0, ...eventStore },
    })
    expect(problems({})).toEqual([])
    expect(problems({ degraded: true, dropped_events: 3 })).toEqual([expect.objectContaining({ severity: 'warning', source: 'vds-server', message: '3 events were not saved to disk' })])
    expect(problems({ degraded: true, failed_batches: 1 })).toEqual([expect.objectContaining({ message: 'The event store had 1 failed operation' })])
  })

  it('flags an unreachable control API', () => {
    const [problem] = collectProblems({ controlApiError: true, connectionStatus: 'connected', events: [] })
    expect(problem).toMatchObject({ severity: 'error', source: 'vds-server' })
  })

  it('reports snapshots that could not be read, but only one problem for a dead server', () => {
    const inputs = { connectionStatus: 'connected' as const, events: [], failedSnapshots: ['adapters', 'faults'] }
    expect(collectProblems(inputs).map((problem) => problem.id)).toEqual(['snapshot-adapters', 'snapshot-faults'])
    expect(collectProblems({ ...inputs, controlApiError: true }).map((problem) => problem.id)).toEqual(['control-api'])
  })
})
