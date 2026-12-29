import { PanelLeftClose, PanelLeftOpen } from 'lucide-react'
import { NavLink } from 'react-router-dom'

import { WorkspaceTools } from '../components/WorkspaceTools'
import type { Theme } from '../hooks/useTheme'
import { navigationGroups } from './navigation'

interface SidebarProps {
  collapsed: boolean
  onToggle: () => void
  theme: Theme
  onToggleTheme: () => void
}

export function Sidebar({ collapsed, onToggle, theme, onToggleTheme }: SidebarProps) {
  return (
    <aside className="sidebar">
      <nav aria-label="Primary navigation" className="sidebar-nav">
        {navigationGroups.map((group) => (
          <div aria-label={group.label} className="nav-group" key={group.label ?? 'home'} role={group.label ? 'group' : undefined}>
            {group.label && <div aria-hidden="true" className="nav-group-heading">{group.label}</div>}
            {group.items.map(({ to, label, icon: Icon }) => (
              <NavLink aria-label={label} className="nav-link" end={to === '/'} key={to} title={label} to={to}>
                <Icon aria-hidden="true" size={18} strokeWidth={1.7} />
                <span className="nav-label">{label}</span>
              </NavLink>
            ))}
          </div>
        ))}
      </nav>
      <WorkspaceTools collapsed={collapsed} onToggleTheme={onToggleTheme} theme={theme} />
      <button
        aria-label={collapsed ? 'Expand navigation' : 'Collapse navigation'}
        className="sidebar-toggle"
        onClick={onToggle}
        title={collapsed ? 'Expand navigation' : 'Collapse navigation'}
        type="button"
      >
        {collapsed ? <PanelLeftOpen aria-hidden="true" size={16} /> : <PanelLeftClose aria-hidden="true" size={16} />}
        <span className="nav-label">Collapse</span>
      </button>
    </aside>
  )
}
