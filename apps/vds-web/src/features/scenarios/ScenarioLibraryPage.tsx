import { FlaskConical, Play, Plus, Workflow } from 'lucide-react'
import { useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'

import { useDevices, useScenarios, useStartScenario } from '../../api/queries'
import { AsyncState } from '../../components/AsyncState'
import { PageHeader } from '../../components/PageHeader'
import { Panel } from '../../components/Panel'
import { useRunStore } from '../../stores/runStore'
import { deviceLabels } from '../../utils/deviceLabels'
import './scenario-library.css'

function editorBase(deviceId: string) {
  return `/devices/${encodeURIComponent(deviceId)}/scenarios`
}

export function ScenarioLibraryPage() {
  const navigate = useNavigate()
  const scenarios = useScenarios()
  const devices = useDevices()
  const start = useStartScenario()
  const setActiveRunId = useRunStore((state) => state.setActiveRunId)
  const [filter, setFilter] = useState('')
  const [search, setSearch] = useState('')
  const names = deviceLabels(devices.data)
  const deviceId = names.has(filter) ? filter : ''
  const query = search.trim().toLowerCase()
  const matching = scenarios.data?.filter((scenario) =>
    (!deviceId || scenario.device_ids.includes(deviceId)) &&
    [scenario.name, scenario.id, ...scenario.device_ids, ...scenario.device_ids.map((id) => names.get(id))]
      .some((text) => text?.toLowerCase().includes(query)),
  )

  function run(id: string) {
    start.mutate(id, {
      onSuccess: (record) => {
        setActiveRunId(record.run_id)
        navigate('/')
      },
    })
  }

  return (
    <div className="page">
      <PageHeader context="Run a packaged test and see the results in Overview." title="Scenarios" />
      <div className="page-body scenario-library">
        <div className="scenario-filters">
          <input aria-label="Search scenarios" onChange={(event) => setSearch(event.target.value)} placeholder="Search scenarios or devices" type="search" value={search} />
          <select aria-label="Filter by device" disabled={!names.size} onChange={(event) => setFilter(event.target.value)} value={deviceId}>
            <option value="">All devices</option>
            {[...names].map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>
          {deviceId ? (
            <>
              <Link className="button" to={editorBase(deviceId)}>View drafts</Link>
              <Link className="button button-primary" to={`${editorBase(deviceId)}/new`}><Plus aria-hidden="true" size={13} /> New scenario</Link>
            </>
          ) : devices.isSuccess && (
            names.size
              ? <span className="muted">Select a device to create a scenario or open drafts.</span>
              : <Link className="inline-link" to="/devices?add=1">Add a device to create a scenario</Link>
          )}
        </div>
        {devices.isError && <AsyncState detail={devices.error.message} kind="error" onRetry={() => void devices.refetch()} title="Device filter unavailable" />}
        <Panel flush icon={FlaskConical} meta={matching ? String(matching.length) : undefined} title="Packaged scenarios">
          {scenarios.isPending && <AsyncState kind="loading" title="Loading scenarios" />}
          {scenarios.isError && <AsyncState detail={scenarios.error.message} kind="error" onRetry={() => void scenarios.refetch()} title="Scenarios unavailable" />}
          {scenarios.isSuccess && scenarios.data.length === 0 && (
            <AsyncState detail={<>Choose a package with tests from the <Link className="inline-link" to="/device-library">Device Library</Link>.</>} kind="empty" title="No packaged scenarios installed" />
          )}
          {scenarios.isSuccess && scenarios.data.length > 0 && matching?.length === 0 && (
            <AsyncState kind="empty" onRetry={() => { setSearch(''); setFilter('') }} retryLabel="Clear filters" title="No matching scenarios" />
          )}
          <ul>
            {matching?.map((scenario) => {
              const target = deviceId || scenario.device_ids[0]
              const selected = start.variables === scenario.id
              return (
                <li className="scenario-library-row" key={scenario.id}>
                  <div className="scenario-library-info">
                    <h3>{scenario.name}</h3>
                    <div className="muted">
                      {scenario.device_ids.map((id) => names.get(id) ?? id).join(', ') || 'No device'} · {scenario.steps} {scenario.steps === 1 ? 'step' : 'steps'} · {scenario.timeout_ms} ms timeout
                    </div>
                  </div>
                  <div className="scenario-library-actions">
                    {target && (
                      <Link aria-label={`Open ${scenario.name} in editor`} className="button button-ghost" to={`${editorBase(target)}/${encodeURIComponent(scenario.id)}`}>
                        <Workflow aria-hidden="true" size={14} /> Open editor
                      </Link>
                    )}
                    <button aria-label={`Run ${scenario.name}`} className="button" disabled={start.isPending} onClick={() => run(scenario.id)} type="button">
                      <Play aria-hidden="true" size={13} /> {selected && start.isPending ? 'Starting…' : 'Run'}
                    </button>
                  </div>
                  {selected && start.isError && <p className="inline-alert error" role="alert">Could not start this test. {start.error.message}</p>}
                </li>
              )
            })}
          </ul>
        </Panel>
      </div>
    </div>
  )
}
