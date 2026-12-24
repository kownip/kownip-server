import { useSyncExternalStore } from 'react'

/** Where the side rail is a bottom bar (Shell.css), which lists the main pages only. */
export const RAIL_BAR_QUERY = '(max-width: 860px)'

const subscribe = (notify: () => void) => {
  const list = window.matchMedia?.(RAIL_BAR_QUERY)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}

/** True at 860px and below (a phone, also on its side, and a small tablet), where the side rail is a bottom bar, following resizes. False where matchMedia is missing. */
export function usePhone(): boolean {
  return useSyncExternalStore(subscribe, () => window.matchMedia?.(RAIL_BAR_QUERY).matches ?? false, () => false)
}
