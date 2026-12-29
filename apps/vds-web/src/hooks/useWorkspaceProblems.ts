import { useMemo } from 'react'

import { useAdapters, useBusTelemetry, useDevices, useFaults, useHealth } from '../api/queries'
import { useEventStore } from '../stores/eventStore'
import { collectProblems } from '../utils/problems'

/** Shared problem list for the status bar and the Overview problems panel. */
export function useWorkspaceProblems() {
  const health = useHealth()
  const adapters = useAdapters()
  const devices = useDevices()
  const faults = useFaults()
  const telemetry = useBusTelemetry()
  const connectionStatus = useEventStore((state) => state.connectionStatus)
  const reconnectAttempt = useEventStore((state) => state.reconnectAttempt)
  const events = useEventStore((state) => state.events)
  const controlApiError = health.isError
  const failedSnapshots = [
    adapters.isError && 'adapters',
    devices.isError && 'devices',
    faults.isError && 'faults',
    telemetry.isError && 'bus telemetry',
  ].filter((name) => name !== false).join(',')
  return useMemo(() => collectProblems({
    controlApiError,
    connectionStatus,
    reconnectAttempt,
    adapters: adapters.data,
    devices: devices.data,
    faults: faults.data,
    telemetry: telemetry.data?.buses,
    eventStore: health.data?.event_store,
    events,
    failedSnapshots: failedSnapshots ? failedSnapshots.split(',') : [],
  }), [adapters.data, connectionStatus, controlApiError, devices.data, events, failedSnapshots, faults.data, health.data?.event_store, reconnectAttempt, telemetry.data?.buses])
}
