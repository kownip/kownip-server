import { Component, type ErrorInfo, type ReactNode } from 'react'
import { openingReady } from '../opening/ready'
import { ErrorPanel } from './ErrorPanel'
import './ErrorBoundary.css'

export interface ErrorBoundaryProps {
  children: ReactNode
  /** What to show after a render error. Default `CrashPanel`. */
  fallback?: (error: unknown) => ReactNode
  /** When this value changes, the boundary shows its children again (give it the route path). */
  resetKey?: unknown
}

interface State {
  failed: boolean
  error: unknown
  resetKey: unknown
}

/** Catches a render error below it and shows `fallback` in place of a blank page. */
export class ErrorBoundary extends Component<ErrorBoundaryProps, State> {
  constructor(props: ErrorBoundaryProps) {
    super(props)
    this.state = { failed: false, error: undefined, resetKey: props.resetKey }
  }

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { failed: true, error }
  }

  static getDerivedStateFromProps(props: ErrorBoundaryProps, state: State): Partial<State> | null {
    if (Object.is(props.resetKey, state.resetKey)) return null
    return { failed: false, error: undefined, resetKey: props.resetKey }
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    console.error('kownip: render error', error, info.componentStack)
    openingReady() // the error is what there is to see
  }

  render() {
    if (!this.state.failed) return this.props.children
    return (this.props.fallback ?? crashPanel)(this.state.error)
  }
}

const crashPanel = (error: unknown) => <CrashPanel error={error} />

/** The default fallback: the error panel with a button that reloads the page. A reload also gets the newest build. */
export function CrashPanel({ error }: { error: unknown }) {
  return (
    <div className="error-boundary">
      <ErrorPanel
        error={error}
        title="This screen stopped working"
        message="kownip cannot show this screen. Reload the page. If the problem continues, send the error to the admin."
        onRetry={() => window.location.reload()}
        retryLabel="Reload"
      />
    </div>
  )
}
