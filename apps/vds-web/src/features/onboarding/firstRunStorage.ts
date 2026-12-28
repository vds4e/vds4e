export const FIRST_RUN_DISMISSED_KEY = 'vds4e-first-run-dismissed'

export function readFirstRunDismissed(): boolean {
  try {
    return window.localStorage.getItem(FIRST_RUN_DISMISSED_KEY) === '1'
  } catch {
    return false
  }
}

export function writeFirstRunDismissed(dismissed: boolean): void {
  try {
    if (dismissed) window.localStorage.setItem(FIRST_RUN_DISMISSED_KEY, '1')
    else window.localStorage.removeItem(FIRST_RUN_DISMISSED_KEY)
  } catch {
    // Storage may be unavailable (e.g. private mode); keep dismissal in memory for this session.
  }
}
