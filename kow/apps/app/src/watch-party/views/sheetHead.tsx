import { createContext, useContext, useLayoutEffect, useRef, type ReactNode } from 'react'
import { BackIcon } from '@kow/shared'
import { joinErrorText } from '../roster'
import { useWatchPartySession } from '../session'
import { useWatchParty } from '../useWatchParty'

/** What a view puts in the phone drawer's header: its title, a Back arrow for a sub-view, and Settings.
    `focusSettings`: the person came back from Settings, so its button takes the focus. */
export interface SheetHead { title: string; back?: () => void; settings?: () => void; focusSettings?: boolean }

/** Set by the phone drawer (WatchPartyWidget): a view then hands its header to the drawer instead of drawing its own. */
export const SheetHeadContext = createContext<((head: SheetHead) => void) | null>(null)

/** Hands the header to the phone drawer, when there is one. True when it did, so the view draws no header of its own. */
export function useSheetHead(head: SheetHead): boolean {
  const set = useContext(SheetHeadContext)
  // The callbacks change on every render; the drawer gets stable ones that call the latest, so this runs only when the
  // title or the set of buttons changes.
  const latest = useRef(head)
  useLayoutEffect(() => { latest.current = head })
  const { title, focusSettings } = head
  const hasBack = !!head.back
  const hasSettings = !!head.settings
  useLayoutEffect(() => {
    set?.({
      title,
      back: hasBack ? () => latest.current.back?.() : undefined,
      settings: hasSettings ? () => latest.current.settings?.() : undefined,
      focusSettings,
    })
  }, [set, title, hasBack, hasSettings, focusSettings])
  return !!set
}

export function Head({ title, onBack, children }: { title: string; onBack?: () => void; children?: ReactNode }) {
  const inSheet = useSheetHead({ title, back: onBack })
  if (inSheet) return null
  return (
    <header className="wp-head">
      {onBack && <button type="button" className="icon-btn wp-back" aria-label="Back" onClick={onBack}><BackIcon /></button>}
      <h2>{title}</h2>
      {children}
    </header>
  )
}

/* ---- not in a room ---- */

export function Joining() {
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  const failed = watchParty?.error
  return (
    <section className="wp-view" aria-label="Joining">
      <Head title="Room" />
      <p className="wp-note" role="status">{failed ? joinErrorText(failed) : watchParty?.pending ? 'Asking the host…' : 'Joining…'}</p>
      <div className="wp-actions"><button type="button" className="btn" onClick={() => session.exit()}>{failed ? 'Back' : 'Cancel'}</button></div>
    </section>
  )
}
