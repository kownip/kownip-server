// The client's phone chrome, on a phone and a touch tablet: the floating Back button at the top left (PhoneTopBar in shared: Back), the mark on Home, and the bottom tab bar (Home, the pages the person chose, and More: three to five tabs, barPages.ts). Home, a title, More and the Shell pages (Library, Search, Preferences) all use it.
import { useLayoutEffect, useRef, type ReactNode } from 'react'
import { Link, useLocation, useNavigate } from 'react-router'
import { BarsIcon, BrowseIcon, CalendarIcon, DiscoverIcon, HomeIcon, KownipMark, SearchIcon, WatchPartyIcon, PHONE_QUERY, PhoneTopBar, revealFrom, usePhoneLayout, switchTab, useHideOnScroll, usePressSpring, useTabLens, useStored, scrollBehavior } from '@kow/shared'
import type { SearchArrival } from '../search/SearchPages'
import { BOTTOM_BAR, type BarPage } from '../storageKeys'
import { useArrival } from '../useArrival'
import { useWatchParty } from '../watch-party/useWatchParty'
import { useBarPages } from './barPages'
import './PhoneChrome.css'

export { PHONE_QUERY, PhoneTopBar, usePhoneLayout }

export type PhoneTab = 'home' | 'library' | 'search' | 'discover' | 'calendar' | 'watchParty' | 'more'

/** The tab to mark for a route: Library for `library/*`, Search for `search`, Discover for `discover`, Calendar for `calendar`, Watch Party for `watch-party/*`, More for More and the pages under it (My Requests,
    Sign in a Device, Preferences, Server Settings, About), Home for `/`. A title (`title/*`, `discover/*`) marks none. */
export function currentTab(pathname: string): PhoneTab | null {
  if (pathname === '/' || pathname === '') return 'home'
  if (pathname === '/library' || pathname.startsWith('/library/')) return 'library'
  if (pathname === '/search') return 'search'
  if (pathname === '/discover') return 'discover'
  if (pathname === '/calendar') return 'calendar'
  if (pathname === '/watch-party' || pathname.startsWith('/watch-party/')) return 'watchParty'
  if (/^\/(more|requests|device|preferences|admin|about)\//.test(`${pathname}/`)) return 'more'
  return null
}

interface Tab { key: PhoneTab; to: string; label: string; icon: ReactNode }

const HOME_TAB: Tab = { key: 'home', to: '/', label: 'Home', icon: <HomeIcon /> }
/** The pages a person can put between Home and More. */
export const PAGE_TABS: Record<BarPage, Tab> = {
  library: { key: 'library', to: '/library', label: 'Library', icon: <BrowseIcon /> },
  search: { key: 'search', to: '/search', label: 'Search', icon: <SearchIcon /> },
  discover: { key: 'discover', to: '/discover', label: 'Discover', icon: <DiscoverIcon /> },
  calendar: { key: 'calendar', to: '/calendar', label: 'Calendar', icon: <CalendarIcon /> },
  watchParty: { key: 'watchParty', to: '/watch-party', label: 'Watch Party', icon: <WatchPartyIcon /> },
}

const MORE_TAB: Tab = { key: 'more', to: '/more', label: 'More', icon: <BarsIcon /> }

/** The tabs of the bar for the pages in it. */
export const barTabs = (inBar: BarPage[]): Tab[] => [HOME_TAB, ...inBar.map((key) => PAGE_TABS[key]), MORE_TAB]

/** The name of a tab in the bar: a phone has room for "Party". */
export function TabName({ tab }: { tab: Tab }) {
  return <span className="lbl">{tab.key === 'watchParty' ? <><span className="ph-wide">Watch </span>Party</> : tab.label}</span>
}

/** Scrolls the page back to the top: the Shell's canvas when there is one, else the window. */
function scrollToTop() {
  const canvas = document.querySelector<HTMLElement>('.app > .canvas')
  const target: HTMLElement | Window = canvas ?? window
  target.scrollTo?.({ top: 0, behavior: scrollBehavior() })
}

/** iOS opens the keyboard only for a field that takes the focus during the tap. The Search page's field comes a moment after it,
    so an unseen field takes the focus first and hands the keyboard on. */
function openKeyboard() {
  const field = document.createElement('input')
  field.type = 'search'
  field.className = 'ph-keyboard'
  field.tabIndex = -1
  field.setAttribute('aria-hidden', 'true')
  document.body.append(field)
  field.focus({ preventScroll: true })
  field.addEventListener('blur', () => field.remove(), { once: true })
}

/** The bottom tab bar: Home, the pages the person chose, and More. It is the settings pages' phone tab bar (the Shell's side rail CSS): a floating
    rounded bar in which the current tab has a glass. The glass goes to the tab that is tapped, and follows a finger as a lens (`useTabLens`). */
export function PhoneTabs({ hidden = false }: { hidden?: boolean } = {}) {
  const { pathname } = useLocation()
  const navigate = useNavigate()
  const { inBar } = useBarPages()
  const tabs = barTabs(inBar)
  const page = currentTab(pathname)
  // A page without a tab of its own is under More.
  const current = page && !tabs.some((tab) => tab.key === page) ? 'more' : page
  const arrived = useArrival('phone tabs', current)
  const inRoom = !!useWatchParty()?.room
  const [bar] = useStored(BOTTOM_BAR)

  // While you are in a room, the way to it has the live dot: its tab, or More.
  const live = (key: PhoneTab) => inRoom && key === (inBar.includes('watchParty') ? 'watchParty' : 'more')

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
    if (currentTab(to) === current && to === pathname) {
      scrollToTop()
      if (to === '/search') document.querySelector<HTMLInputElement>('.sr-field input')?.focus({ preventScroll: true })
      return
    }
    // From a page under More, its tab goes back to it: that page slides out to the right.
    if (to === '/more' && current === 'more') { revealFrom(navigate, to, 'close'); return }
    // A page with no tab of its own (a title) is at the left of them all.
    const place = (key: PhoneTab | null) => tabs.findIndex((tab) => tab.key === key)
    const search = to === '/search'
    if (search) openKeyboard()
    void switchTab(navigate, to, place(currentTab(to)) >= place(current) ? 1 : -1, search ? { focusSearch: true } satisfies SearchArrival : undefined)
  }

  // The same bar as the settings pages: the Shell's phone side rail (Shell.css), in a `.ph-rail` box.
  return (
    <div className="ph-rail" data-hidden={hidden || undefined} data-wide={bar === 'full' || undefined}>
      <nav ref={nav} className="side-rail" aria-label="Main" data-material="side-rail" data-arrived={arrived || undefined} onDragStart={(event) => event.preventDefault()}>
        <ul className="side-rail-list">
          {tabs.map((tab) => (
            <li key={tab.key}>
              <Link to={tab.to} data-to={tab.to} aria-label={live(tab.key) ? `${tab.label}, in a Watch Party room` : tab.label} aria-current={current === tab.key ? 'page' : undefined}
                onClick={(event) => {
                  if (event.metaKey || event.ctrlKey || event.shiftKey) return
                  event.preventDefault()
                  go(tab.to)
                }}>
                {tab.icon}
                {live(tab.key) && <span className="ph-live" aria-hidden="true" />}
                <TabName tab={tab} />
              </Link>
            </li>
          ))}
        </ul>
        <div ref={lens} className="rail-lens" aria-hidden="true" inert />
      </nav>
    </div>
  )
}

/** The floating Back button and the tab strip, in the phone layout only. Home has the mark at the top left: it is part of the page, so
    it scrolls away with the artwork. */
export function PhoneChrome({ hidden, onBack, actions }: { hidden: boolean; onBack?: () => void; actions?: ReactNode }) {
  const phone = usePhoneLayout()
  const { pathname } = useLocation()
  if (!phone) return null
  return (
    <>
      {pathname === '/' && <KownipMark className="ph-mark" />}
      <PhoneTopBar hidden={hidden} onBack={onBack} actions={actions} />
      <PhoneTabs hidden={hidden} />
    </>
  )
}

/** The phone chrome for a page that scrolls the window (Home, a title, More), with its own hide-on-scroll. */
export function WindowPhoneChrome({ onBack, actions }: { onBack?: () => void; actions?: ReactNode }) {
  const { pathname } = useLocation()
  const hidden = useHideOnScroll('window', pathname)
  return <PhoneChrome hidden={hidden} onBack={onBack} actions={actions} />
}
