import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { Dialog } from './Dialog'

function Harness() {
  const [open, setOpen] = useState(false)
  return (
    <>
      <button onClick={() => setOpen(true)} type="button">Open</button>
      {open && (
        <Dialog
          closeDisabled
          footer={null}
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

  it('hides its keys from page shortcuts and stays open while closing is disabled', async () => {
    const user = userEvent.setup()
    render(<Harness />)
    await user.click(screen.getByRole('button', { name: 'Open' }))
    window.addEventListener('keydown', pageShortcut)

    await user.keyboard('{Delete}{Escape}')
    expect(pageShortcut).not.toHaveBeenCalled()
    expect(screen.getByRole('dialog')).toBeInTheDocument()
  })
})
