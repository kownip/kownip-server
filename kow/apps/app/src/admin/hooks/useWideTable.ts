import { COLUMNS_QUERY } from '@kow/shared'
import { useSyncExternalStore } from 'react'

/** The width from which a `DataTable` is a table. Under it each row is a small card (see DataTable.css). */
export const WIDE_TABLE = COLUMNS_QUERY

const subscribe = (notify: () => void) => {
  const list = window.matchMedia?.(WIDE_TABLE)
  list?.addEventListener('change', notify)
  return () => list?.removeEventListener('change', notify)
}

/** True where a `DataTable` is drawn as a table, following resizes. True where matchMedia is missing. */
export const useWideTable = () => useSyncExternalStore(subscribe, () => window.matchMedia?.(WIDE_TABLE).matches ?? true, () => true)
