import {
  ArrowRight,
  Check,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CircleHelp,
  Copy,
  ListChecks,
  X,
} from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { useLoadAdapter } from '../../api/queries'
import { BusTag } from '../../components/BusTag'
import { Panel } from '../../components/Panel'
import type { Adapter } from '../../types/api'
import type {
  AdapterOverviewItem,
  ChecklistStep,
  ChecklistStepStatus,
  FirstRunSummary,
} from './firstRunModel'
import './onboarding.css'

const stepIcons: Record<ChecklistStepStatus, typeof CircleCheck> = {
  done: CircleCheck,
  pending: CircleDashed,
  error: CircleAlert,
  unknown: CircleHelp,
}

function adapterDotTone(adapter: AdapterOverviewItem): string {
  if (adapter.state === 'loaded') return 'ok'
  if (adapter.state === 'error' || adapter.readiness === 'unavailable') return 'err'
  return 'warn'
}

function adapterShortState(adapter: AdapterOverviewItem): string {
  if (adapter.state === 'loaded') return adapter.devicePath ?? 'loaded'
  if (adapter.state === 'error') return 'error'
  if (adapter.readiness === 'unavailable') return `${adapter.driver} unavailable`
  if (adapter.readiness === 'authorization_required') return 'needs auth'
  return 'ready'
}

function CopyCommandButton({ text, label = 'Copy command' }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false)
  const copy = () => {
    navigator.clipboard?.writeText(text).then(() => {
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1_600)
    }).catch(() => setCopied(false))
  }
  return (
    <button aria-label={copied ? 'Copied' : label} className="button button-sm" onClick={copy} type="button">
      {copied ? <Check aria-hidden="true" size={13} /> : <Copy aria-hidden="true" size={13} />}
      {copied ? 'Copied' : 'Copy'}
    </button>
  )
}

function LoadReadyAdaptersButton({ adapters }: { adapters: Adapter[] }) {
  const loadAdapter = useLoadAdapter()
  const [state, setState] = useState<{ loading: boolean; error?: string }>({ loading: false })

  const loadAll = async () => {
    setState({ loading: true })
    try {
      for (const adapter of adapters) await loadAdapter.mutateAsync(adapter.id)
      setState({ loading: false })
    } catch (caught) {
      setState({ loading: false, error: caught instanceof Error ? caught.message : 'Adapter load failed' })
    }
  }

  return (
    <>
      <button className="button button-primary button-sm" disabled={state.loading} onClick={() => void loadAll()} type="button">
        {state.loading ? 'Loading…' : adapters.length === 1 ? `Load ${adapters[0].id}` : `Load ${adapters.length} adapters`}
      </button>
      {state.error && <span className="onboarding-error" role="alert">{state.error}</span>}
    </>
  )
}

export function FirstRunReopenButton({ summary, onReopen }: { summary: FirstRunSummary; onReopen: () => void }) {
  return (
    <button
      aria-label={`Open first run checklist (${summary.completedCount} of ${summary.totalCount} complete)`}
      className="button button-ghost button-sm"
      onClick={onReopen}
      type="button"
    >
      <ListChecks aria-hidden="true" size={13} />
      First run
      {!summary.allComplete && (
        <span className="onboarding-trigger-count">{summary.completedCount}/{summary.totalCount}</span>
      )}
    </button>
  )
}

function StepCard({ step, summary }: { step: ChecklistStep; summary: FirstRunSummary }) {
  const Icon = stepIcons[step.status]
  const visibleAdapters = step.id === 'adapter' ? summary.adapters.slice(0, 4) : []
  const hiddenAdapterCount = step.id === 'adapter' ? Math.max(0, summary.adapters.length - visibleAdapters.length) : 0
  const showLoadButton = step.id === 'adapter' && step.status !== 'done' && summary.loadableAdapters.length > 0

  return (
    <li className={`onboarding-step step-${step.status}`}>
      <div className="onboarding-step-head">
        <Icon aria-hidden="true" className="onboarding-step-icon" size={16} />
        <span className="onboarding-step-title">{step.title}</span>
        <span className="onboarding-step-state">{step.statusLabel}</span>
      </div>
      <p className="onboarding-step-summary">{step.summary}</p>
      {step.detail && <p className="onboarding-step-detail">{step.detail}</p>}
      {visibleAdapters.length > 0 && (
        <div aria-label="Configured adapters" className="onboarding-adapters">
          {visibleAdapters.map((adapter) => (
            <span
              className="onboarding-adapter-chip"
              key={adapter.id}
              title={`${adapter.name} (${adapter.driver}) · ${adapter.state} · readiness: ${adapter.readiness}`}
            >
              <i aria-hidden="true" className={`status-dot ${adapterDotTone(adapter)}`} />
              <span>{adapter.name}: {adapterShortState(adapter)}</span>
            </span>
          ))}
          {hiddenAdapterCount > 0 && (
            <span className="onboarding-adapter-chip">+{hiddenAdapterCount} more</span>
          )}
        </div>
      )}
      {step.command && (
        <div className="onboarding-inline-cmd">
          <code>{step.command}</code>
          <CopyCommandButton label={`Copy ${step.command}`} text={step.command} />
        </div>
      )}
      {(showLoadButton || step.action) && (
        <div className="onboarding-step-foot">
          {showLoadButton && <LoadReadyAdaptersButton adapters={summary.loadableAdapters} />}
          {step.action && (
            <Link className="onboarding-step-link" to={step.action.to}>
              {step.action.label} <ArrowRight aria-hidden="true" size={13} />
            </Link>
          )}
        </div>
      )}
    </li>
  )
}

export function FirstRunChecklist({ summary, onDismiss }: { summary: FirstRunSummary; onDismiss: () => void }) {
  const [selectedKey, setSelectedKey] = useState<string>('')
  const activeTarget = summary.exampleTargets.find((target) => target.key === selectedKey) ?? summary.exampleTargets[0]

  return (
    <Panel
      actions={(
        <button aria-label="Dismiss first run checklist" className="button button-ghost button-sm" onClick={onDismiss} type="button">
          <X aria-hidden="true" size={14} /> Dismiss
        </button>
      )}
      className="onboarding-panel"
      flush
      icon={ListChecks}
      meta={`${summary.completedCount} of ${summary.totalCount} complete`}
      title="First run"
    >
      <div className="onboarding-body">
        <ol className="onboarding-steps">
          {summary.steps.map((step) => (
            <StepCard key={step.id} step={step} summary={summary} />
          ))}
        </ol>

        <div className="onboarding-example">
          <div className="onboarding-example-block">
            <div className="onboarding-example-head">
              <h3>Launch an example</h3>
              {activeTarget && (
                <span className="onboarding-example-target">
                  <BusTag bus={activeTarget.busType} />
                  <span>{activeTarget.deviceLabel}</span>
                  <code>{activeTarget.devicePath}</code>
                </span>
              )}
              {summary.exampleTargets.length > 1 && (
                <select
                  aria-label="Example target device node"
                  className="onboarding-target-select"
                  onChange={(event) => setSelectedKey(event.target.value)}
                  value={activeTarget?.key ?? ''}
                >
                  {summary.exampleTargets.map((target) => (
                    <option key={target.key} value={target.key}>
                      {target.deviceLabel} ({target.devicePath})
                    </option>
                  ))}
                </select>
              )}
            </div>

            {activeTarget ? (
              <>
                <div className="onboarding-cmd-row">
                  <code>{activeTarget.command}</code>
                  <CopyCommandButton label={`Copy example command for ${activeTarget.devicePath}`} text={activeTarget.command} />
                </div>
                <p className="onboarding-example-note">
                  {activeTarget.note ? `${activeTarget.note} ` : ''}
                  Reference: <code>{activeTarget.guidePath}</code>
                </p>
              </>
            ) : (
              <>
                <div className="onboarding-cmd-row">
                  <code>{summary.fallbackExampleCommand}</code>
                  <CopyCommandButton label={`Copy ${summary.fallbackExampleCommand}`} text={summary.fallbackExampleCommand} />
                </div>
                <p className="onboarding-example-note">
                  Builds and probes active device nodes in <code>examples/</code> once an adapter with an attached device is loaded.
                  {summary.hasScenarios ? ' You can also run a packaged scenario with Run scenario above.' : ''}
                </p>
              </>
            )}
          </div>

          <div className="onboarding-example-block">
            <div className="onboarding-example-head">
              <h3>Observe the first transaction</h3>
            </div>
            <p className="onboarding-example-note">
              Transactions appear live in Recent transactions and Bus activity below as soon as an application or scenario exercises a device.
            </p>
            <div className="onboarding-observe-links">
              <Link className="button button-sm" to="/transactions">
                Transactions <ArrowRight aria-hidden="true" size={13} />
              </Link>
              <Link className="button button-sm" to="/waveform">
                Logic Analyzer <ArrowRight aria-hidden="true" size={13} />
              </Link>
            </div>
          </div>
        </div>
      </div>
    </Panel>
  )
}
