import { X } from 'lucide-react'
import { useEffect, useId, useRef, useState, type ReactNode } from 'react'

interface DialogProps {
  title: string
  /** Secondary text next to the title. */
  subtitle?: string
  icon?: ReactNode
  children: ReactNode
  footer: ReactNode
  className?: string
  /** `alertdialog` interrupts for a decision and is described by its body. */
  role?: 'dialog' | 'alertdialog'
  /** Blocks every way of closing while an operation runs. */
  closeDisabled?: boolean
  onClose: () => void
}

const focusableSelector = 'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])'

/**
 * Modal dialog. Keeps the focus inside, closes on Escape or a click outside,
 * and returns the focus to where it was. Mark the control to focus first with
 * `data-autofocus`.
 */
export function Dialog({ title, subtitle, icon, children, footer, className = '', role = 'dialog', closeDisabled = false, onClose }: DialogProps) {
  const id = useId()
  const dialogRef = useRef<HTMLDivElement>(null)
  // Read before the dialog mounts, while the opener still has the focus.
  const [opener] = useState(() => document.activeElement)

  useEffect(() => {
    const dialog = dialogRef.current
    const first = dialog?.querySelector<HTMLElement>('[data-autofocus]') ?? dialog
    first?.focus()
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus()
    }
  }, [opener])

  useEffect(() => {
    // Captured on the document, so it works wherever the focus is and hides the key from the page behind.
    const onKeyDown = (event: KeyboardEvent) => {
      const dialog = dialogRef.current
      if (!dialog) return
      if (event.key === 'Escape') {
        event.preventDefault()
        event.stopPropagation()
        if (!closeDisabled) onClose()
        return
      }
      if (event.key !== 'Tab') return
      const focusable = [...dialog.querySelectorAll<HTMLElement>(focusableSelector)]
      const first = focusable[0] ?? dialog
      const last = focusable.at(-1) ?? dialog
      const current = document.activeElement
      const outside = current === dialog || !dialog.contains(current)
      if (event.shiftKey ? outside || current === first : outside || current === last) {
        event.preventDefault()
        ;(event.shiftKey ? last : first).focus()
      }
    }
    document.addEventListener('keydown', onKeyDown, true)
    return () => document.removeEventListener('keydown', onKeyDown, true)
  }, [closeDisabled, onClose])

  return (
    <div
      className="dialog-backdrop"
      // Page shortcuts must not act on what is behind the dialog.
      onKeyDown={(event) => event.stopPropagation()}
      onMouseDown={(event) => { if (event.target === event.currentTarget && !closeDisabled) onClose() }}
    >
      <div
        aria-describedby={role === 'alertdialog' ? `${id}-body` : undefined}
        aria-labelledby={`${id}-title`}
        aria-modal="true"
        className={`dialog ${className}`.trim()}
        ref={dialogRef}
        role={role}
        tabIndex={-1}
      >
        <header>
          {icon}
          <h2 id={`${id}-title`}>{title}</h2>
          {subtitle && <span className="dialog-subtitle">{subtitle}</span>}
          <button aria-label="Close" className="icon-button sm dialog-close" disabled={closeDisabled} onClick={onClose} type="button">
            <X aria-hidden="true" size={14} />
          </button>
        </header>
        <div className="dialog-body" id={`${id}-body`}>{children}</div>
        <footer>{footer}</footer>
      </div>
    </div>
  )
}
