import { Plus } from 'lucide-react'
import { Link } from 'react-router-dom'

import { PageHeader } from '../../components/PageHeader'
import { SignalConnectionsPanel } from '../../components/SignalConnectionsPanel'
import { useSessionTransactions } from '../../hooks/useSessionTransactions'
import { FirstRunChecklist, FirstRunReopenButton } from '../onboarding/FirstRunChecklist'
import { useFirstRunChecklist } from '../onboarding/useFirstRunChecklist'
import { AttentionPanel } from './AttentionPanel'
import { BusTimelinePanel } from './BusTimelinePanel'
import { LiveDevicePath } from './LiveDevicePath'
import { RecentTransactionsPanel } from './RecentTransactionsPanel'
import { RunScenarioMenu } from './RunScenarioMenu'
import { ScenarioRunPanel } from './ScenarioRunPanel'
import './overview.css'

/**
 * Workbench overview: the live path from the application under test through
 * the Linux device ABI to each virtual device, the running scenario, what
 * needs attention, and the newest bus traffic.
 */
export function OverviewPage() {
  const transactions = useSessionTransactions()
  const firstRun = useFirstRunChecklist(transactions)
  return (
    <div className="page overview-page">
      <PageHeader
        actions={(
          <>
            {!firstRun.visible && <FirstRunReopenButton onReopen={firstRun.reopen} summary={firstRun.summary} />}
            <Link className="button button-sm" to="/adapters?new=1"><Plus aria-hidden="true" size={12} /> Adapter</Link>
            <Link className="button button-sm" to="/devices?add=1"><Plus aria-hidden="true" size={12} /> Device</Link>
            <RunScenarioMenu />
          </>
        )}
        title="Overview"
      />
      <div className="page-body overview-body">
        {firstRun.visible && <FirstRunChecklist onDismiss={firstRun.dismiss} summary={firstRun.summary} />}
        <div className="overview-top panes">
          <LiveDevicePath transactions={transactions} />
          <div className="overview-side panes">
            <ScenarioRunPanel />
            <AttentionPanel transactions={transactions} />
          </div>
        </div>
        <div className="overview-bottom panes">
          <RecentTransactionsPanel transactions={transactions} />
          <BusTimelinePanel transactions={transactions} />
        </div>
        <SignalConnectionsPanel />
      </div>
    </div>
  )
}
