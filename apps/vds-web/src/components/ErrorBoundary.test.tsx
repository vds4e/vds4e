import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'

import { ErrorBoundary } from './ErrorBoundary'

describe('ErrorBoundary', () => {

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
