import { Plug, Plus, TestTubeDiagonal } from 'lucide-react'
import { Link } from 'react-router-dom'

import { PageHeader } from '../../components/PageHeader'
import { SignalConnectionsPanel } from '../../components/SignalConnectionsPanel'
import { useSessionTransactions } from '../../hooks/useSessionTransactions'
import { FirstRunChecklist, FirstRunReopenButton } from '../onboarding/FirstRunChecklist'
import { useFirstRunChecklist } from '../onboarding/useFirstRunChecklist'
import { AttentionPanel } from './AttentionPanel'
import { BusTimelinePanel } from './BusTimelinePanel'
import { LiveDevicePath } from './LiveDevicePath'
import { QuickDemo } from './QuickDemo'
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
            <RunScenarioMenu />
            <Link className="button button-primary button-sm" to="/devices?add=1"><Plus aria-hidden="true" size={14} /> Add device</Link>
          </>
        )}
        title="Overview"
      />
      <div className="page-body overview-body">
        {firstRun.visible && (
          <FirstRunChecklist onDismiss={firstRun.dismiss} summary={firstRun.summary}>
            <div className="start-choices">
              <QuickDemo />
              <Link className="start-choice" to="/devices?add=1">
                <Plug aria-hidden="true" size={20} />
                <span>
                  <strong>Connect a device</strong>
                  <small>Set up a virtual device for your Linux app.</small>
                </span>
              </Link>
              <Link className="start-choice" to="/scenarios">
                <TestTubeDiagonal aria-hidden="true" size={20} />
                <span>
                  <strong>Run a test</strong>
                  <small>Choose a scenario and check the results.</small>
                </span>
              </Link>
            </div>
          </FirstRunChecklist>
        )}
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
