// The client's phone chrome, on a phone and a touch tablet: the shared top bar (PhoneTopBar in shared: the mark, a search field, the
// buttons at the right) and the bottom tab bar (Home, Library, Calendar while it is on, and Watch Party while it is on and placed in the bottom bar). More opens from the avatar in the top bar. Home, a title, More and the Shell pages (Library, Search, Preferences) all use it.
import { useLayoutEffect, useRef, type ReactNode } from 'react'
import { Link, useLocation, useNavigate } from 'react-router'
import { BrowseIcon, CalendarIcon, HomeIcon, WatchPartyIcon, PHONE_QUERY, PhoneTopBar, usePhoneLayout, switchTab, useHideOnScroll, usePressSpring, useTabLens, useStored, scrollBehavior } from '@kow/shared'
import { useCalendarEnabled } from '../calendar/settings'
import { useWatchPartyEnabled, useWatchPartyPlace } from '../watch-party/enabled'
import { BOTTOM_BAR } from '../storageKeys'
import { useArrival } from '../useArrival'
import { useWatchParty } from '../watch-party/useWatchParty'
import { PhoneAccount } from './PhoneAccount'
import { PhoneWatchPartyButton } from './PhoneWatchParty'
import './PhoneChrome.css'

export { PHONE_QUERY, PhoneTopBar, usePhoneLayout }

export type PhoneTab = 'home' | 'library' | 'calendar' | 'watchParty'

/** The buttons at the right of the phone top bar, on every page and in the admin portal: the Watch Party button (only while Watch Party is on and placed in the top bar), then the account button. */
function PhoneBarButtons() {
  return <><PhoneWatchPartyButton /><PhoneAccount /></>
}

/** The phone top bar's right slot (App gives it through PhoneBarActions). */
export const PHONE_BAR_ACTIONS = <PhoneBarButtons />

/** The tab to mark for a route: Library for `library/*`, Calendar for `calendar`, Watch Party for `watch-party/*`, Home for `/`. Other pages (More and the pages under it, a title,
    Search) mark none. */
export function currentTab(pathname: string): PhoneTab | null {
  if (pathname === '/' || pathname === '') return 'home'
  if (pathname === '/library' || pathname.startsWith('/library/')) return 'library'
  if (pathname === '/calendar') return 'calendar'
  if (pathname === '/watch-party' || pathname.startsWith('/watch-party/')) return 'watchParty'
  return null
}

interface Tab { key: PhoneTab; to: string; label: string; icon: ReactNode }

const TABS: Tab[] = [
  { key: 'home', to: '/', label: 'Home', icon: <HomeIcon /> },
  { key: 'library', to: '/library', label: 'Library', icon: <BrowseIcon /> },
]

const CALENDAR_TAB: Tab = { key: 'calendar', to: '/calendar', label: 'Calendar', icon: <CalendarIcon /> }
const WATCH_PARTY_TAB: Tab = { key: 'watchParty', to: '/watch-party', label: 'Watch Party', icon: <WatchPartyIcon /> }

/** Scrolls the page back to the top: the Shell's canvas when there is one, else the window. */
function scrollToTop() {
  const canvas = document.querySelector<HTMLElement>('.app > .canvas')
  const target: HTMLElement | Window = canvas ?? window
  target.scrollTo?.({ top: 0, behavior: scrollBehavior() })
}

/** The bottom tab bar: Home, Library, and Calendar and Watch Party while they are on. It is the settings pages' phone tab bar (the Shell's side rail CSS): a floating
    rounded bar in which the current tab has a glass. The glass goes to the tab that is tapped, and follows a finger as a lens (`useTabLens`). */
export function PhoneTabs({ hidden = false }: { hidden?: boolean } = {}) {
  const { pathname } = useLocation()
  const navigate = useNavigate()
  const current = currentTab(pathname)
  const arrived = useArrival('phone tabs', current)
  const [calendarOn] = useCalendarEnabled()
  const enabled = useWatchPartyEnabled()
  const placement = useWatchPartyPlace()
  const watchPartyOn = enabled && placement === 'bottom'
  const inRoom = !!useWatchParty()?.room
  const [bar] = useStored(BOTTOM_BAR)
  const tabs = [...TABS, ...(calendarOn ? [CALENDAR_TAB] : []), ...(watchPartyOn ? [WATCH_PARTY_TAB] : [])]

  const nav = useRef<HTMLElement>(null)
  const lens = useRef<HTMLDivElement>(null)
  useTabLens(nav, lens)
  usePressSpring(nav, (el) => el.dataset.to, 'a[data-to]')

  // The mini player and the toasts read this mark to sit above the strip.
  useLayoutEffect(() => {
    const root = document.documentElement
    root.dataset.phoneTabs = ''
    return () => { delete root.dataset.phoneTabs }
  }, [])

  const go = (to: string) => {
    if (currentTab(to) === current && to === pathname) { scrollToTop(); return }
    // A page with no tab of its own (a title, Search) is at the left of them all.
    const place = (key: PhoneTab | null) => tabs.findIndex((tab) => tab.key === key)
    void switchTab(navigate, to, place(currentTab(to)) >= place(current) ? 1 : -1)
  }

  // The same bar as the settings pages: the Shell's phone side rail (Shell.css), in a `.ph-rail` box.
  return (
    <div className="ph-rail" data-hidden={hidden || undefined} data-wide={bar === 'full' || undefined}>
      <nav ref={nav} className="side-rail" aria-label="Main" data-material="side-rail" data-arrived={arrived || undefined} onDragStart={(event) => event.preventDefault()}>
        <ul className="side-rail-list">
          {tabs.map((tab) => (
            <li key={tab.key}>
              <Link to={tab.to} data-to={tab.to} aria-label={tab.key === 'watchParty' && inRoom ? 'Watch Party, in a room' : undefined} aria-current={current === tab.key ? 'page' : undefined}
                onClick={(event) => {
                  if (event.metaKey || event.ctrlKey || event.shiftKey) return
                  event.preventDefault()
                  go(tab.to)
                }}>
                {tab.icon}
                {tab.key === 'watchParty' && inRoom && <span className="ph-live" aria-hidden="true" />}
                <span className="lbl">{tab.label}</span>
              </Link>
            </li>
          ))}
        </ul>
        <div ref={lens} className="rail-lens" aria-hidden="true" inert />
      </nav>
    </div>
  )
}

/** The top bar and the tab strip, in the phone layout only. */
export function PhoneChrome({ hidden, onBack }: { hidden: boolean; onBack?: () => void }) {
  const phone = usePhoneLayout()
  if (!phone) return null
  return (
    <>
      <PhoneTopBar hidden={hidden} onBack={onBack} />
      <PhoneTabs hidden={hidden} />
    </>
  )
}

/** The phone chrome for a page that scrolls the window (Home, a title, More), with its own hide-on-scroll. */
export function WindowPhoneChrome({ onBack }: { onBack?: () => void }) {
  const { pathname } = useLocation()
  const hidden = useHideOnScroll('window', pathname)
  return <PhoneChrome hidden={hidden} onBack={onBack} />
}
