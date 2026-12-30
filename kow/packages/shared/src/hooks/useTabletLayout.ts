import { useSyncExternalStore } from 'react'
import { TABLET_QUERY } from '../layoutQueries'

const subscribe = (notify: () => void) => {
  const list = window.matchMedia?.(TABLET_QUERY)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}

/** True on a touch tablet, which has the phone layout with room to spare. False where matchMedia is missing. */
export function useTabletLayout(): boolean {
  return useSyncExternalStore(subscribe, () => window.matchMedia?.(TABLET_QUERY).matches ?? false, () => false)
}
