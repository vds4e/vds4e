import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, it, vi } from 'vitest'

import { CopyButton } from './CopyButton'

it('reports the real outcome of the clipboard write', async () => {
  const user = userEvent.setup()
  const write = vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValueOnce(new Error('denied'))
  render(<CopyButton label="Copy command" text="modprobe cuse" />)
  await user.click(screen.getByRole('button', { name: 'Copy command' }))
  expect(await screen.findByRole('button', { name: 'Copy failed' })).toBeInTheDocument()
  write.mockResolvedValueOnce()
  await user.click(screen.getByRole('button', { name: 'Copy failed' }))
  expect(await screen.findByRole('button', { name: 'Copied' })).toBeInTheDocument()
  expect(write).toHaveBeenLastCalledWith('modprobe cuse')
})
