import { BookOpen, Moon, Settings, Sun } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import type { Theme } from '../hooks/useTheme'
import { Dialog } from './Dialog'

interface WorkspaceToolsProps {
  collapsed: boolean
  theme: Theme
  onToggleTheme: () => void
}

const guides = [
  { to: '/scenarios', title: 'Try a packaged test', hint: 'Run a scenario against virtual devices without a Linux adapter.' },
  { to: '/devices?add=1', title: 'Connect your application', hint: 'Choose a device, connect it to an adapter and start the adapter to make it available in Linux.' },
  { to: '/transactions', title: 'Inspect traffic', hint: 'Select a transaction to compare the bytes sent and received.' },
]

export function WorkspaceTools({ collapsed, theme, onToggleTheme }: WorkspaceToolsProps) {
  const [panel, setPanel] = useState<'Settings' | 'Documentation' | null>(null)
  const close = () => setPanel(null)
  const tools = [
    { name: 'Settings', icon: Settings },
    { name: 'Documentation', icon: BookOpen },
  ] as const

  return (
    <>
      {tools.map(({ name, icon: Icon }) => (
        <button aria-label={name} className="nav-link workspace-tool" key={name} onClick={() => setPanel(name)} title={name} type="button">
          <Icon aria-hidden="true" size={18} strokeWidth={1.7} />
          {!collapsed && <span className="nav-label">{name}</span>}
        </button>
      ))}
      {panel && (
        <Dialog
          className="workspace-preferences"
          footer={<button className="button" onClick={close} type="button">Done</button>}
          onClose={close}
          title={panel}
        >
          {panel === 'Settings' ? (
            <>
              <h3>Appearance</h3>
              <p className="muted">Choose a theme for this browser.</p>
              <div className="theme-options">
                {(['dark', 'light'] as const).map((option) => (
                  <button
                    aria-pressed={theme === option}
                    className={theme === option ? 'button button-primary' : 'button'}
                    key={option}
                    onClick={() => { if (theme !== option) onToggleTheme() }}
                    type="button"
                  >
                    {option === 'dark' ? <Moon size={15} /> : <Sun size={15} />}
                    {option === 'dark' ? 'Dark' : 'Light'}
                  </button>
                ))}
              </div>
            </>
          ) : (
            <>
              {guides.map((guide) => (
                <div key={guide.to}>
                  <Link className="inline-link" onClick={close} to={guide.to}>{guide.title}</Link>
                  <p className="muted">{guide.hint}</p>
                </div>
              ))}
              <a className="inline-link" href="https://github.com/vds4e/vds4e/tree/main/docs" rel="noreferrer" target="_blank">Open the full documentation on GitHub ↗</a>
            </>
          )}
        </Dialog>
      )}
    </>
  )
}
