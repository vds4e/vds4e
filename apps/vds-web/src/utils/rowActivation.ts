import type { KeyboardEvent } from 'react'

/** Props that let a table row be used with the mouse and with Enter or Space. */
export function rowActivation(activate: () => void) {
  return {
    onClick: activate,
    onKeyDown: (event: KeyboardEvent<HTMLElement>) => {
      // Buttons and links inside the row keep their own keys.
      if (event.target !== event.currentTarget) return
      if (event.key !== 'Enter' && event.key !== ' ') return
      event.preventDefault()
      activate()
    },
    tabIndex: 0,
  }
}
