import { Component, type ErrorInfo, type ReactNode } from 'react'

import { AsyncState } from './AsyncState'

interface ErrorBoundaryProps {
  children: ReactNode
}

interface ErrorBoundaryState {
  error: Error | null
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error('Unhandled UI error:', error, info.componentStack)
  }

  handleReset = () => {
    this.setState({ error: null })
  }

  render() {
    if (this.state.error) {
      return (
        <div className="error-boundary-shell">
          <AsyncState
            centered
            detail={this.state.error.message || 'An unexpected rendering error occurred.'}
            kind="error"
            onRetry={this.handleReset}
            retryLabel="Try again"
            title="Something went wrong"
          />
        </div>
      )
    }
    return this.props.children
  }
}
