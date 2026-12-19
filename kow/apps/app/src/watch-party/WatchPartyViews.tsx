// The Watch Party widget's panel and the room view. The other views (rooms to join, members, settings, invite) are in views/.
import { useEffect, useRef, useState } from 'react'
import { usePhone } from '@kow/shared'
import { useWatchPartySession } from './session'
import { useWatchParty } from './useWatchParty'
import { SettingsFields, SettingsList, useSettingsTabs, type SettingsSection } from './views/RoomSettings'
import { InviteBody } from './views/Invite'
import { Joining, useSheetHead } from './views/sheetHead'
import { Browse } from './views/Browse'
import { RoomHome, type RoomPlace } from './views/RoomHome'
import { Launcher } from './views/Launcher'

/** `sheet`: in the phone drawer, else in a dropdown. In a room both give the view a header (SheetHeadContext). */
export function WatchPartyPanel({ onClose, variant, sheet }: { onClose: () => void; variant: 'header' | 'player'; sheet: boolean }) {
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  const phone = usePhone()
  // The header menu on a wide window is the launcher; the phone drawer and the player's dropdown are the room itself.
  if (variant === 'header' && !phone) return <Launcher onClose={onClose} />
  if (watchParty?.room) return <RoomSheet onClose={onClose} place={variant === 'header' ? 'drawer' : sheet ? 'player' : 'menu'} />
  if (session.entered) return <Joining />
  return <Browse />
}

/* ---- the room: the phone drawer and the player's dropdown ---- */

type Page = 'main' | 'invite' | 'settings' | SettingsSection

/** The page that Back opens. */
const UP: Record<Exclude<Page, 'main'>, Page> = { invite: 'main', settings: 'main', room: 'settings', playback: 'settings', device: 'settings' }

/** The room in the phone drawer and in the player's dropdown: the room, then one page for Invite, for the settings list and for each section of it. A page comes in
    from the side it lies on. Going in puts the focus at the start of the page; Back puts it on the control that opened the page. */
function RoomSheet({ onClose, place }: { onClose: () => void; place: RoomPlace }) {
  const room = useWatchParty()!.room!
  const tabs = useSettingsTabs()
  const [at, setAt] = useState<{ page: Page; from?: Page }>({ page: 'main' })
  // A host who became a guest has no page for the room's own settings.
  const lost = (at.page === 'room' || at.page === 'playback') && !tabs.some((t) => t.id === at.page)
  const page = lost ? 'settings' : at.page
  const { from } = at
  const moved = page !== 'main' && from === UP[page] ? 'forward' : from ? 'back' : undefined
  const go = (next: Page) => setAt({ page: next, from: page })
  const up = page === 'main' ? undefined : () => go(UP[page])
  const tab = tabs.find((t) => t.id === page)
  const title = page === 'main' ? room.name : page === 'invite' ? 'Invite' : tab?.label ?? 'Room Settings'
  // On the main page the header has Settings. Every member opens it: their device's settings and Leave are there.
  useSheetHead({ title, back: up, settings: page === 'main' ? () => go('settings') : undefined, focusSettings: page === 'main' && from === 'settings' })

  const box = useRef<HTMLElement>(null)
  useEffect(() => {
    const el = box.current
    if (!el || !from) return
    const body = el.closest('.drawer-body, .wp-pop-body')
    if (body) body.scrollTop = 0
    // Back on the main page from Settings: the header focuses its Settings button.
    if (moved === 'back' && page === 'main' && from === 'settings') return
    const opener = moved === 'back' ? el.querySelector<HTMLElement>(`[data-key="${from}"]`) : null
    ;(opener ?? el).focus()
  }, [page, from, moved])

  return (
    <section key={page} ref={box} className="wp-view wp-page" data-moved={moved} aria-label={title} tabIndex={-1}>
      {page === 'main' ? <RoomHome place={place} onInvite={() => go('invite')} done={onClose} />
        : page === 'invite' ? <InviteBody />
        : tab ? <SettingsFields section={tab.id} />
        : <SettingsList onPick={go} done={onClose} />}
    </section>
  )
}
