import { useSyncExternalStore } from 'react'

import { RAIL_BAR_QUERY } from '../layoutQueries'

const subscribe = (notify: () => void) => {
  const list = window.matchMedia?.(RAIL_BAR_QUERY)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}

/** True at 860px and below and on a touch tablet, where the side rail is a bottom bar, following resizes. False where matchMedia is missing. */
export function usePhone(): boolean {
  return useSyncExternalStore(subscribe, () => window.matchMedia?.(RAIL_BAR_QUERY).matches ?? false, () => false)
}
