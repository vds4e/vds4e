import { AlertTriangle, X } from 'lucide-react'
import { Suspense, useState } from 'react'
import { Outlet } from 'react-router-dom'

import { AsyncState } from '../components/AsyncState'
import { EventDetailDrawer } from '../components/EventDetailDrawer'
import { useTheme } from '../hooks/useTheme'
import { useEventStore } from '../stores/eventStore'
import { Sidebar } from './Sidebar'
import { StatusBar } from './StatusBar'
import { TopBar } from './TopBar'

const SIDEBAR_KEY = 'vds4e-sidebar-collapsed'

function readCollapsed() {
  try {
    return window.localStorage.getItem(SIDEBAR_KEY) === '1'
  } catch {
    return false
  }
}

export function AppShell() {
  const { theme, toggleTheme } = useTheme()
  const [collapsed, setCollapsed] = useState(readCollapsed)
  const resyncRequired = useEventStore((state) => state.resyncRequired)
  const clearResyncRequired = useEventStore((state) => state.clearResyncRequired)
  const toggleSidebar = () => setCollapsed((current) => {
    const next = !current
    try {
      window.localStorage.setItem(SIDEBAR_KEY, next ? '1' : '0')
    } catch {
      // Collapse state is a per-browser convenience only.
    }
    return next
  })

  return (
    <div className={`app-shell${collapsed ? ' sidebar-collapsed' : ''}`}>
      <TopBar />
      <Sidebar collapsed={collapsed} onToggle={toggleSidebar} onToggleTheme={toggleTheme} theme={theme} />
      <main className="workspace">
        {resyncRequired && (
          <div className="inline-alert warn workspace-resync" role="alert">
            <AlertTriangle aria-hidden="true" size={14} />
            <span>Event stream fell behind the server buffer. Queries have been resynchronized; some intermediate live events may have been skipped.</span>
            <button aria-label="Dismiss resync notice" className="icon-button sm" onClick={clearResyncRequired} type="button">
              <X aria-hidden="true" size={12} />
            </button>
          </div>
        )}
        <Suspense fallback={<AsyncState centered kind="loading" title="Loading view" />}>
          <Outlet />
        </Suspense>
      </main>
      <StatusBar onToggleTheme={toggleTheme} theme={theme} />
      <EventDetailDrawer />
    </div>
  )
}
