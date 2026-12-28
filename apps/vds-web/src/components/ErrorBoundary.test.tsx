import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { AsyncState } from './AsyncState'
import { ErrorBoundary } from './ErrorBoundary'

describe('ErrorBoundary and AsyncState retry', () => {
  it('renders a retry button in AsyncState when onRetry is provided', async () => {
    const user = userEvent.setup()
    const onRetry = vi.fn()
    render(<AsyncState detail="backend timeout" kind="error" onRetry={onRetry} title="Request failed" />)

    await user.click(screen.getByRole('button', { name: 'Retry' }))
    expect(onRetry).toHaveBeenCalledTimes(1)
  })

  it('catches rendering errors in ErrorBoundary and recovers when reset', async () => {
    const user = userEvent.setup()
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    let shouldExplode = true

    function FlakyChild() {
      if (shouldExplode) throw new Error('boom from render')
      return <p>Recovered content</p>
    }

    render(
      <ErrorBoundary>
        <FlakyChild />
      </ErrorBoundary>,
    )
    expect(screen.getByRole('alert')).toHaveTextContent('Something went wrong')
    expect(screen.getByText('boom from render')).toBeInTheDocument()

    shouldExplode = false
    await user.click(screen.getByRole('button', { name: 'Try again' }))
    expect(screen.getByText('Recovered content')).toBeInTheDocument()
    errorSpy.mockRestore()
  })
})
