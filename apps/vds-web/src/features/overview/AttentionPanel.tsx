import { ArrowRight, CircleAlert, CircleCheck, CircleX, Info, TriangleAlert } from 'lucide-react'
import { useMemo } from 'react'
import { Link } from 'react-router-dom'

import { useAdapters } from '../../api/queries'
import { CopyButton } from '../../components/CopyButton'
import { LoadAdaptersButton } from '../../components/LoadAdaptersButton'
import { Panel } from '../../components/Panel'
import { useWorkspaceProblems } from '../../hooks/useWorkspaceProblems'
import type { LiveTransaction } from '../transactions/transactionModel'
import { adapterAccessHint, missingKernelModule } from '../../utils/adapterAccess'
import { busLabel } from '../adapters/adapterModel'
import { hostPrerequisites } from './overviewModel'

const icons = { error: CircleX, warning: CircleAlert, info: Info }

/** Problems already shown as prerequisites, failed transactions or in the device path. */
const explainedElsewhere = /^(adapter-unavailable|adapter-auth|adapter-unloaded|adapter-empty|device-unbound|events)-/

/** What needs the developer's attention, host prerequisites first. */
export function AttentionPanel({ transactions }: { transactions: LiveTransaction[] }) {
  const adapters = useAdapters()
  const problems = useWorkspaceProblems()
  const prerequisites = useMemo(() => hostPrerequisites(adapters.data), [adapters.data])
  const failed = useMemo(() => transactions.filter((transaction) => transaction.status === 'error'), [transactions])
  const others = useMemo(() => problems.filter((problem) => !explainedElsewhere.test(problem.id)), [problems])
  const missing = prerequisites.missingModules
  const connected = prerequisites.nodesOpen === prerequisites.nodesTotal

  return (
    <Panel className="overview-attention" flush title="Attention">
      <ul className="att-list">
        {failed.length > 0 && (
          <li className="att-row">
            <TriangleAlert aria-hidden="true" className="att-icon warn" size={18} />
            <span className="att-text"><span><b className="text-warn">{failed.length}</b> rejected transaction{failed.length === 1 ? '' : 's'}</span><small>last: {failed[0].deviceId} · {failed[0].errorCode ?? 'error'}</small></span>
            <Link className="att-link" to="/transactions?result=failed">Inspect <ArrowRight aria-hidden="true" size={14} /></Link>
          </li>
        )}
        {others.map((problem) => {
          const Icon = icons[problem.severity]
          return (
            <li className="att-row" key={problem.id}>
              <Icon aria-label={problem.severity} className={`att-icon ${problem.severity === 'error' ? 'err' : problem.severity === 'warning' ? 'warn' : 'info'}`} size={18} />
              <span className="att-text">{problem.message}<small><code>{problem.source}</code>{problem.detail ? ` · ${problem.detail}` : ''}</small></span>
              {problem.to && <Link className="att-link" to={problem.to}>Inspect <ArrowRight aria-hidden="true" size={14} /></Link>}
            </li>
          )
        })}
        {adapters.isError && !adapters.data && (
          <li className="att-row">
            <CircleX aria-hidden="true" className="att-icon err" size={18} />
            <span className="att-text">Cannot check connections<small>{adapters.error.message}</small></span>
            <button className="button button-sm" onClick={() => void adapters.refetch()} type="button">Retry</button>
          </li>
        )}
        {prerequisites.blockedAdapters.map((adapter) => (
          <li className="att-row" key={adapter.id}>
            <TriangleAlert aria-hidden="true" className="att-icon warn" size={18} />
            <span className="att-text">{adapter.id} cannot start<small>{adapterAccessHint(adapter)}</small></span>
            <Link className="att-link" to={`/adapters?adapter=${encodeURIComponent(adapter.id)}`}>Inspect <ArrowRight aria-hidden="true" size={14} /></Link>
          </li>
        ))}
        {missing.map((module) => {
          const buses = new Set(adapters.data?.filter((adapter) =>
            adapter.bindings.length && adapter.state !== 'loaded' && missingKernelModule(adapter) === module,
          ).map((adapter) => busLabel(adapter.bus_type)))
          const command = `sudo modprobe ${module}`
          return (
            <li className="att-row" key={module}>
              <TriangleAlert aria-hidden="true" className="att-icon warn" size={18} />
              <span className="att-text">
                {[...buses].join(' / ')} needs permission
                <small>Run this on the Linux host, then start the adapter.</small>
                <code className="att-command">{command}</code>
              </span>
              <CopyButton text={command} />
            </li>
          )
        })}
        {missing.length > 0 && (
          <li className="att-row">
            <span />
            <Link className="att-link" to="/adapters">Open adapters</Link>
            <button className="button button-sm" disabled={adapters.isFetching} onClick={() => void adapters.refetch()} type="button">Check again</button>
          </li>
        )}
        {prerequisites.loadableAdapters.length > 0 ? (
          <li className="att-row">
            <TriangleAlert aria-hidden="true" className="att-icon warn" size={18} />
            <span className="att-text">
              {prerequisites.loadableAdapters.length} adapter{prerequisites.loadableAdapters.length === 1 ? ' is' : 's are'} stopped
              <small>{prerequisites.loadableAdapters.map((adapter) => adapter.id).join(', ')} · start to connect to Linux</small>
            </span>
            <LoadAdaptersButton adapters={prerequisites.loadableAdapters} errorClassName="att-error" />
          </li>
        ) : !missing.length && adapters.isSuccess && prerequisites.failedAdapters.length === 0 && prerequisites.blockedAdapters.length === 0 && (
          prerequisites.nodesTotal > 0 ? (
            <li className="att-row">
              {connected
                ? <CircleCheck aria-hidden="true" className="att-icon ok" size={18} />
                : <Info aria-hidden="true" className="att-icon info" size={18} />}
              <span className="att-text">{connected ? 'Linux connections ready' : 'Checking Linux connections'}<small>{prerequisites.nodesOpen} of {prerequisites.nodesTotal} devices connected</small></span>
            </li>
          ) : (
            <li className="att-row">
              <Info aria-hidden="true" className="att-icon info" size={18} />
              <span className="att-text">No Linux connections yet<small>Connect a device when you want to use it from an app.</small></span>
            </li>
          )
        )}
      </ul>
    </Panel>
  )
}
