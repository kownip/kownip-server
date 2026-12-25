// `#/watch-party`: Watch Party as a page (the Watch Party tab in the bottom bar on a phone, or the button in the top bar). With the
// button, Back returns to where you came from.
// Not in a room: the rooms to join, then Join with code and Create room at the foot of the screen, above the tab bar on a phone.
// In a room: the same parts as the phone drawer (views/RoomHome.tsx), with Settings beside the room's name. Invite
// (`#/watch-party/invite`) and Room Settings (`#/watch-party/settings` -> `#/watch-party/settings/:section`) are pages of their own.
import type { ReactNode } from 'react'
import { Navigate, useNavigate, useParams } from 'react-router'
import { BackIcon, SlidersIcon, slideTo } from '@kow/shared'
import { TopBar } from '../home/page/TopBar'
import { ChromeProvider } from '../home/chrome'
import { tokensChrome } from '../home/TokensChrome'
import { usePhoneLayout } from '../phone/PhoneChrome'
import { closeWatchParty } from '../phone/PhoneWatchParty'
import { BrowseActions, Farewell, RoomList } from './views/Browse'
import { InviteBody } from './views/Invite'
import { RoomHome } from './views/RoomHome'
import { SettingsFields, SettingsList, useSettingsTabs } from './views/RoomSettings'
import { useWatchPartyPlace } from './enabled'
import { DraftProvider } from './draft'
import { WatchPartyDesk } from './desk/WatchPartyDesk'
import { useWatchPartySession } from './session'
import { useWatchParty } from './useWatchParty'
import './WatchPartyWidget.css'
import './WatchPartyPage.css'

function Section({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section className="wpp-section" aria-label={title}>
      {title && <h2 className="wpp-head">{title}</h2>}
      {children}
    </section>
  )
}

function SubPage({ title, backTo, children }: { title: string; backTo: string; children: ReactNode }) {
  const navigate = useNavigate()
  const phone = usePhoneLayout()
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  if (!watchParty?.room && !session.entered) return <Navigate to="/watch-party" replace />
  const back = () => void slideTo(navigate, backTo, 'back')
  return (
    <ChromeProvider value={tokensChrome}>
      <div className="hm lgp">
        <TopBar onBack={back} current={null} />
        <main className="wpp-main">
          <div className="wpp-subhead">
            {!phone && (
              <button type="button" className="icon-btn wpp-back" aria-label="Back" onClick={back}>
                <BackIcon />
              </button>
            )}
            <h1 className="wpp-title">{title}</h1>
          </div>
          {watchParty?.room ? children : <p className="wp-note" role="status">Joining…</p>}
        </main>
      </div>
    </ChromeProvider>
  )
}

function OutOfRoom() {
  const session = useWatchPartySession()
  return (
    <>
      <Farewell />
      {session.entered && <p className="wp-note" role="status">Joining…</p>}
      <Section title="Rooms to join"><RoomList /></Section>
      <div className="wpp-foot"><BrowseActions /></div>
    </>
  )
}

/** `#/watch-party`: the phone's page below, or the wide window's desk (desk/WatchPartyDesk.tsx). */
export function WatchPartyPage() {
  const phone = usePhoneLayout()
  const inRoom = !!useWatchParty()?.room
  const { entered } = useWatchPartySession()
  return <DraftProvider scope={inRoom && entered ? String(entered.id) : undefined}>{phone ? <PhonePage /> : <WatchPartyDesk />}</DraftProvider>
}

function PhonePage() {
  const navigate = useNavigate()
  const watchParty = useWatchParty()
  const place = useWatchPartyPlace()
  const inRoom = !!watchParty?.room
  return (
    <ChromeProvider value={tokensChrome}>
      <div className="hm lgp">
        <TopBar onBack={place === 'top' ? () => closeWatchParty(navigate) : undefined} current={null} />
        <main className="wpp-main">
          <div className="wpp-subhead">
            <h1 className="wpp-title">{inRoom ? watchParty.room!.name : 'Watch Party'}</h1>
            {inRoom && <button type="button" className="icon-btn wpp-settings" aria-label="Settings" onClick={() => void slideTo(navigate, '/watch-party/settings', 'forward')}><SlidersIcon /></button>}
          </div>
          {inRoom ? <RoomHome place="page" onInvite={() => void slideTo(navigate, '/watch-party/invite', 'forward')} /> : <OutOfRoom />}
        </main>
      </div>
    </ChromeProvider>
  )
}

/** `#/watch-party/invite`: dedicated Invite & share page, one step in from the room. */
export function WatchPartyInvitePage() {
  return (
    <SubPage title="Invite" backTo="/watch-party">
      <div className="wpp-stack"><InviteBody /></div>
    </SubPage>
  )
}

/** `#/watch-party/settings`: the same list as the phone drawer's, one page for each section, then Leave Room. */
export function WatchPartySettingsPage() {
  const navigate = useNavigate()
  return (
    <SubPage title="Room Settings" backTo="/watch-party">
      <SettingsList onPick={(section) => void slideTo(navigate, `/watch-party/settings/${section}`, 'forward')} done={() => undefined} />
    </SubPage>
  )
}

/** `#/watch-party/settings/:section`: one Room settings section (`room`, `playback`, `device`) on its own page. */
export function WatchPartySettingsSectionPage() {
  const { section } = useParams()
  const watchParty = useWatchParty()
  const tabs = useSettingsTabs()
  const tab = tabs.find((t) => t.id === section)
  if (watchParty?.room && !tab) return <Navigate to="/watch-party/settings" replace />
  return (
    <SubPage title={tab?.label ?? 'Room Settings'} backTo="/watch-party/settings">
      {tab && <div className="wpp-stack"><SettingsFields section={tab.id} /></div>}
    </SubPage>
  )
}
