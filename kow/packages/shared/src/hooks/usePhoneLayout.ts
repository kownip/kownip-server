import { useSyncExternalStore } from 'react'

import { PHONE_QUERY } from '../layoutQueries'

const subscribe = (notify: () => void) => {
  const list = window.matchMedia?.(PHONE_QUERY)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}

/** True in the phone layout (a narrow window or a touch tablet), following resizes. False where matchMedia is missing. */
export function usePhoneLayout(): boolean {
  return useSyncExternalStore(subscribe, () => window.matchMedia?.(PHONE_QUERY).matches ?? false, () => false)
}
