import { useState } from 'react'

import { useEventStore } from '../stores/eventStore'

/**
 * Calls `reset` while rendering when the event IDs have restarted, so that a
 * component can correct IDs in its state before it compares them with new ones.
 */
export function useEventRestart(reset: (lastEventId: number) => void) {
  const restartCount = useEventStore((state) => state.restartCount)
  const [seen, setSeen] = useState(restartCount)
  if (seen === restartCount) return
  setSeen(restartCount)
  reset(useEventStore.getState().lastEventId)
}
