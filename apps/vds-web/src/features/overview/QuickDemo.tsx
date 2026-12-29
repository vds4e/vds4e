import { Rocket } from 'lucide-react'
import { Link } from 'react-router-dom'

import { useRun, useScenarios, useStartScenario } from '../../api/queries'
import { useRunStore } from '../../stores/runStore'
import { humanize } from '../../utils/format'

// Only offer known identification examples. A different installed test might erase flash.
const demos = [
  { id: 'bme280-identify-calibration', description: 'Read the BME280 sensor ID and calibration data.' },
  { id: 'mt25ql256-read-jedec-id', description: 'Read the flash chip’s JEDEC ID.' },
]

export function QuickDemo() {
  const scenarios = useScenarios()
  const demo = demos.find(({ id }) => scenarios.data?.some((item) => item.id === id))
  const start = useStartScenario()
  const setActiveRunId = useRunStore((state) => state.setActiveRunId)
  const run = useRun(start.data?.status === 'queued' || start.data?.status === 'running' ? start.data.run_id : null)
  const record = run.data ?? start.data
  const busy = start.isPending || (!run.isError && (record?.status === 'queued' || record?.status === 'running'))

  if (!demo && !scenarios.isPending && !scenarios.isError) {
    return (
      <Link className="start-choice" to="/device-library">
        <Rocket aria-hidden="true" size={20} />
        <span><strong>Quick start</strong><small>Find the BME280 demo package in Device Library.</small></span>
      </Link>
    )
  }

  return (
    <>
      <button
        className="start-choice"
        disabled={busy || scenarios.isPending}
        onClick={() => {
          if (scenarios.isError) void scenarios.refetch()
          else if (demo) start.mutate(demo.id, { onSuccess: (result) => setActiveRunId(result.run_id) })
        }}
        type="button"
      >
        <Rocket aria-hidden="true" size={20} />
        <span>
          <strong>{busy ? 'Running demo…' : 'Quick start'}</strong>
          <small>{scenarios.isError ? 'Could not load demos. Click to retry.' : demo?.description ?? 'Finding an example…'}</small>
        </span>
      </button>
      {start.error && <span role="alert">Demo could not start. {start.error.message}</span>}
      {run.isError && <span role="alert">Demo started, but its result is unavailable. <button className="button button-sm" onClick={() => void run.refetch()} type="button">Check again</button></span>}
      {record && !busy && !run.isError && (
        <span role="status">Demo {humanize(record.status).toLowerCase()}. {record.error} <Link className="inline-link" to="/transactions">View traffic</Link></span>
      )}
    </>
  )
}
