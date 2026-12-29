import { useCallback, useState, type ReactNode } from 'react'

import { Dialog } from '../components/Dialog'

interface ConfirmOptions {
  title: string
  /** What is lost and what is kept. */
  body: ReactNode
  confirmLabel: string
}

/**
 * Asks before an action that loses something. Render `confirmDialog` once in
 * the component; `confirm` resolves to the user's answer.
 */
export function useConfirm() {
  const [request, setRequest] = useState<ConfirmOptions & { resolve: (confirmed: boolean) => void }>()

  const confirm = useCallback(
    (options: ConfirmOptions) => new Promise<boolean>((resolve) => setRequest({ ...options, resolve })),
    [],
  )
  const answer = (confirmed: boolean) => {
    request?.resolve(confirmed)
    setRequest(undefined)
  }

  const confirmDialog = request && (
    <Dialog
      className="dialog-confirm"
      footer={(
        <>
          <button className="button" data-autofocus onClick={() => answer(false)} type="button">Cancel</button>
          <button className="button button-danger" onClick={() => answer(true)} type="button">{request.confirmLabel}</button>
        </>
      )}
      onClose={() => answer(false)}
      role="alertdialog"
      title={request.title}
    >
      {request.body}
    </Dialog>
  )
  return { confirm, confirmDialog }
}
