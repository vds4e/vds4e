import { AlertTriangle, Inbox, LoaderCircle, RotateCcw, WifiOff } from 'lucide-react'
import type { ReactNode } from 'react'

interface AsyncStateProps {
  kind: 'loading' | 'empty' | 'error' | 'disconnected'
  title: string
  detail?: ReactNode
  centered?: boolean
  onRetry?: () => void
  retryLabel?: string
}

const icons = {
  loading: LoaderCircle,
  empty: Inbox,
  error: AlertTriangle,
  disconnected: WifiOff,
}

export function AsyncState({ kind, title, detail, centered = false, onRetry, retryLabel = 'Retry' }: AsyncStateProps) {
  const Icon = icons[kind]
  return (
    <div className={`async-state async-${kind}${centered ? ' centered' : ''}`} role={kind === 'error' ? 'alert' : 'status'}>
      <Icon aria-hidden="true" className={kind === 'loading' ? 'spin' : ''} size={15} />
      <div className="async-state-body">
        <strong>{title}</strong>
        {detail && <p>{detail}</p>}
        {onRetry && (
          <div className="async-state-actions">
            <button className="button button-sm" onClick={onRetry} type="button">
              <RotateCcw aria-hidden="true" size={12} /> {retryLabel}
            </button>
          </div>
        )}
      </div>
    </div>
  )
}
