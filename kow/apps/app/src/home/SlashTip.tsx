import { useCallback, useEffect, useState } from 'react'
import { Keycap, Spotlight, defineTextKey, readStored, writeStored } from '@kow/shared'
import { APP_KEYS } from '../storageKeys'

const SEEN = defineTextKey(APP_KEYS.slashTip, false, (v) => v === '1', () => '1')

/** A one-time spotlight on the search pane's `/` hint, shown the first time search opens. It is marked seen as soon
    as it shows, so it never repeats. `target` must be stable (a `useCallback`): it finds the hint. */
export function SlashTip({ target }: { target: () => HTMLElement | null }) {
  const [open, setOpen] = useState(() => !readStored(SEEN))
  useEffect(() => { if (open) writeStored(SEEN, true) }, [open])
  // The `/` hint is hidden on a phone, which has no such key: light the whole field there.
  const lit = useCallback(() => {
    const el = target()
    return el && getComputedStyle(el).display !== 'none' ? el : el?.closest<HTMLElement>('.hm-field') ?? null
  }, [target])
  const close = useCallback(() => setOpen(false), [])
  if (!open) return null
  return (
    <Spotlight target={lit} label="Tip: Search Shortcut" title="Search From Anywhere" onClose={close}>
      Press <Keycap>/</Keycap> on Home to open search. Press <Keycap>Enter</Keycap> on an empty search to open the full search page.
    </Spotlight>
  )
}
