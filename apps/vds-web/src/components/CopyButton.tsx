import { Check, Copy } from 'lucide-react'
import { useState } from 'react'

interface CopyButtonProps {
  text: string
  label?: string
  /** Icon only, for dense rows and panel headers. */
  compact?: boolean
}

/** Copies text and reports the outcome; the clipboard is missing on plain-HTTP hosts. */
export function CopyButton({ text, label = 'Copy', compact = false }: CopyButtonProps) {
  const [state, setState] = useState<'idle' | 'copied' | 'failed'>('idle')
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text)
      setState('copied')
    } catch {
      setState('failed')
    }
    window.setTimeout(() => setState('idle'), 1_600)
  }
  const outcome = state === 'copied' ? 'Copied' : state === 'failed' ? 'Copy failed' : undefined
  const Icon = state === 'copied' ? Check : Copy
  return (
    <button
      aria-label={outcome ?? label}
      className={compact ? 'icon-button sm' : 'button button-sm'}
      onClick={() => void copy()}
      title={compact ? outcome ?? label : undefined}
      type="button"
    >
      <Icon aria-hidden="true" size={13} />
      {compact ? state === 'failed' && <span className="text-err">!</span> : outcome ?? 'Copy'}
    </button>
  )
}
