import { useState } from 'react'

import { useLoadAdapter } from '../api/queries'
import type { Adapter } from '../types/api'

/** Loads the adapters one after another and shows the first failure. */
export function LoadAdaptersButton({ adapters, errorClassName, label = 'Load' }: { adapters: Adapter[]; errorClassName: string; label?: string }) {
  const loadAdapter = useLoadAdapter()
  const [state, setState] = useState<{ loading: boolean; error?: string }>({ loading: false })
  const loadAll = async () => {
    setState({ loading: true })
    try {
      for (const adapter of adapters) await loadAdapter.mutateAsync(adapter.id)
      setState({ loading: false })
    } catch (caught) {
      setState({ loading: false, error: caught instanceof Error ? caught.message : 'Adapter load failed' })
    }
  }
  return (
    <>
      <button className="button button-primary button-sm" disabled={state.loading} onClick={() => void loadAll()} type="button">
        {state.loading ? 'Loading…' : label}
      </button>
      {state.error && <span className={errorClassName} role="alert">{state.error}</span>}
    </>
  )
}
