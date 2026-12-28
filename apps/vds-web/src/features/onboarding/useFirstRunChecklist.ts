import { useCallback, useEffect, useMemo, useState } from 'react'

import {
  useAdapters,
  useBusTelemetry,
  useDevices,
  useHealth,
  useScenarios,
} from '../../api/queries'
import { useEventStore } from '../../stores/eventStore'
import type { LiveTransaction } from '../transactions/transactionModel'
import { buildFirstRunSummary, type FirstRunSummary } from './firstRunModel'
import { readFirstRunDismissed, writeFirstRunDismissed } from './firstRunStorage'

/**
 * Live first-run checklist state and localStorage-persisted visibility controls.
 * Stays hidden until every snapshot has settled, and counts as dismissed for later
 * visits once all steps have been completed.
 */
export function useFirstRunChecklist(transactions: LiveTransaction[]) {
  const health = useHealth()
  const devices = useDevices()
  const adapters = useAdapters()
  const telemetry = useBusTelemetry()
  const scenarios = useScenarios()
  const connectionStatus = useEventStore((state) => state.connectionStatus)

  const [dismissed, setDismissed] = useState<boolean>(readFirstRunDismissed)
  const [forceOpen, setForceOpen] = useState(false)

  const summary = useMemo<FirstRunSummary>(() => {
    const healthStatus = health.isError
      ? 'error'
      : health.isPending
        ? 'pending'
        : health.data?.status === 'ok'
          ? 'ok'
          : 'unknown'
    return buildFirstRunSummary({
      health: { status: healthStatus, rawStatus: health.data?.status },
      connectionStatus,
      devices: {
        status: devices.isError ? 'error' : devices.isPending ? 'pending' : 'ready',
        items: devices.data,
      },
      adapters: {
        status: adapters.isError ? 'error' : adapters.isPending ? 'pending' : 'ready',
        items: adapters.data,
      },
      telemetry: {
        status: telemetry.isError ? 'error' : telemetry.isPending ? 'pending' : 'ready',
        buses: telemetry.data?.buses,
      },
      transactions,
      scenariosCount: scenarios.data?.length,
    })
  }, [
    adapters.data,
    adapters.isError,
    adapters.isPending,
    connectionStatus,
    devices.data,
    devices.isError,
    devices.isPending,
    health.data?.status,
    health.isError,
    health.isPending,
    scenarios.data?.length,
    telemetry.data?.buses,
    telemetry.isError,
    telemetry.isPending,
    transactions,
  ])

  const settled = !health.isPending && !devices.isPending && !adapters.isPending && !telemetry.isPending
  const visible = forceOpen || (settled && !dismissed && !summary.allComplete)

  useEffect(() => {
    if (summary.allComplete) writeFirstRunDismissed(true)
  }, [summary.allComplete])

  const dismiss = useCallback(() => {
    setForceOpen(false)
    setDismissed(true)
    writeFirstRunDismissed(true)
  }, [])

  const reopen = useCallback(() => {
    setDismissed(false)
    writeFirstRunDismissed(false)
    setForceOpen(true)
  }, [])

  return { summary, visible, dismiss, reopen }
}
