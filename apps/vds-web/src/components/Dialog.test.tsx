import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { StrictMode, useState } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { useConfirm } from '../hooks/useConfirm'
import { Dialog } from './Dialog'

function Harness({ closeDisabled = false }: { closeDisabled?: boolean }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <button onClick={() => setOpen(true)} type="button">Open</button>
      {open && (
        <Dialog
          closeDisabled={closeDisabled}
          footer={<button type="button">Save</button>}
          onClose={() => setOpen(false)}
          title="Settings"
        >
          <input aria-label="Name" data-autofocus />
        </Dialog>
      )}
    </>
  )
}

describe('Dialog', () => {
  const pageShortcut = vi.fn()
  afterEach(() => {
    window.removeEventListener('keydown', pageShortcut)
    pageShortcut.mockClear()
  })

  it('moves the focus in, keeps it inside and returns it on Escape', async () => {
    const user = userEvent.setup()
    render(<StrictMode><Harness /></StrictMode>)
    await user.click(screen.getByRole('button', { name: 'Open' }))

    expect(screen.getByRole('dialog', { name: 'Settings' })).toHaveAttribute('aria-modal', 'true')
    expect(screen.getByRole('textbox', { name: 'Name' })).toHaveFocus()
    await user.tab()
    expect(screen.getByRole('button', { name: 'Save' })).toHaveFocus()
    await user.tab()
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    await user.tab({ shift: true })
    expect(screen.getByRole('button', { name: 'Save' })).toHaveFocus()

    await user.keyboard('{Escape}')
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Open' })).toHaveFocus()
  })

  it('hides its keys from page shortcuts and stays open while closing is disabled', async () => {
    const user = userEvent.setup()
    render(<Harness closeDisabled />)
    await user.click(screen.getByRole('button', { name: 'Open' }))
    window.addEventListener('keydown', pageShortcut)

    await user.keyboard('{Delete}{Escape}')
    expect(pageShortcut).not.toHaveBeenCalled()
    expect(screen.getByRole('dialog')).toBeInTheDocument()
  })
})

describe('useConfirm', () => {
  function ConfirmHarness({ onAnswer }: { onAnswer: (confirmed: boolean) => void }) {
    const { confirm, confirmDialog } = useConfirm()
    const ask = async () => onAnswer(await confirm({ title: 'Delete draft?', body: 'It is gone for good.', confirmLabel: 'Delete' }))
    return <><button onClick={() => void ask()} type="button">Ask</button>{confirmDialog}</>
  }

  it('starts on Cancel and reports the answer', async () => {
    const user = userEvent.setup()
    const onAnswer = vi.fn()
    render(<ConfirmHarness onAnswer={onAnswer} />)

    await user.click(screen.getByRole('button', { name: 'Ask' }))
    expect(screen.getByRole('alertdialog', { name: 'Delete draft?' })).toHaveAccessibleDescription('It is gone for good.')
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus()
    await user.keyboard('{Enter}')
    expect(onAnswer).toHaveBeenLastCalledWith(false)

    await user.click(screen.getByRole('button', { name: 'Ask' }))
    await user.click(screen.getByRole('button', { name: 'Delete' }))
    expect(onAnswer).toHaveBeenLastCalledWith(true)
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument()
  })
})
