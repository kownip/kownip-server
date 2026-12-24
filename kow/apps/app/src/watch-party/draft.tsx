// What a person typed or opened on the Watch Party page, kept above its two designs (the phone's page and the wide window's
// desk), so a turn of the phone does not lose it. In the drawer and the player's dropdown there is no `DraftProvider`, and a
// draft is plain state of its component.
import { createContext, use, useCallback, useMemo, useState, type ReactNode } from 'react'

type Values = Readonly<Record<string, unknown>>
type Update = (change: (values: Values) => Values) => void
const DraftContext = createContext<{ values: Values; update: Update } | null>(null)

const NONE: Values = {}

/** `scope` is the room, or nothing outside one: the drafts of one do not go on in another. */
export function DraftProvider({ scope, children }: { scope: string | undefined; children: ReactNode }) {
  const [values, update] = useState(NONE)
  const [seen, setSeen] = useState(scope)
  if (scope !== seen) { setSeen(scope); update(NONE) }
  const drafts = useMemo(() => ({ values, update }), [values])
  return <DraftContext value={drafts}>{children}</DraftContext>
}

/** `useState`, kept in the page's drafts under `key` ("part/name"). The two designs share a draft by its key. */
export function useDraft<T>(key: string, initial: T): [T, (next: T | ((old: T) => T)) => void] {
  const drafts = use(DraftContext)
  const [own, setOwn] = useState(initial)
  const update = drafts?.update
  const set = (next: T | ((old: T) => T)) => {
    if (!update) return setOwn(next)
    update((values) => ({ ...values, [key]: typeof next === 'function' ? (next as (old: T) => T)(key in values ? values[key] as T : initial) : next }))
  }
  return [drafts ? (key in drafts.values ? drafts.values[key] as T : initial) : own, set]
}

/** Forgets the drafts of one part, when the person closes or cancels it. */
export function useClearDraft() {
  const update = use(DraftContext)?.update
  return useCallback((part: string) => update?.((values) => Object.fromEntries(Object.entries(values).filter(([key]) => !key.startsWith(`${part}/`)))), [update])
}
