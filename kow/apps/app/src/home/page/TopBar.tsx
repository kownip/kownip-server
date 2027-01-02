import { useEffect, useState, type ButtonHTMLAttributes, type CSSProperties, type KeyboardEvent, type ReactNode } from 'react'
import { useLocation, useNavigate } from 'react-router'
import { AccountMenu, BrowseIcon, CalendarIcon, DiscoverIcon, HomeIcon, Keycap, KownipMark, KownipWordmark, SearchIcon, useAuth } from '@kow/shared'
import type { CardHit } from '../../search/card/useTitle'
import { useChrome } from '../chrome'
import { Popover } from '../Popover'
import { FINDER_SCALE, LARGE_LIST, useLarge, useSpot } from '../finderSpot'
import { WatchPartyWidget } from '../../watch-party/WatchPartyWidget'
import { WindowPhoneChrome, usePhoneLayout } from '../../phone/PhoneChrome'
import { RequestCard } from '../../search/RequestCard'
import { useCalendarEnabled } from '../../calendar/settings'
import { useArrival } from '../../useArrival'
import { Finder, isTyping } from './Finder'

/** The main navigation: items sit straight on the bar. Only the chosen one (the open search, else the current page) has a glass
    (HomePage.css). */
function NavStrip({ current, children }: { current: NavPage | null; children: ReactNode }) {
  const arrived = useArrival('top nav', current)
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
    if (!step) return
    const all = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('.hm-nav-btn'))
    const at = all.indexOf(document.activeElement as HTMLElement)
    if (at < 0) return
    event.preventDefault()
    all[(at + step + all.length) % all.length]?.focus()
  }
  return (
    <nav className="hm-nav-wrap" aria-label="Main">
      <div className="hm-nav" role="toolbar" aria-label="Main" data-arrived={arrived || undefined} onKeyDown={onKeyDown}>{children}</div>
    </nav>
  )
}

/** One item of the main navigation. Icon-only ones say their name in a tooltip. */
function NavBtn({ label, icon, goKey, ...rest }: { label: string; icon?: ReactNode; goKey?: string } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className="icon-btn hm-nav-btn" aria-label={icon ? label : undefined} {...rest}>
      {icon ?? label}
      {goKey && <span className="hm-go-hint" aria-hidden="true"><Keycap>{goKey}</Keycap></span>}
      {icon && <span className="tip" aria-hidden="true" data-material="tip">{label}</span>}
    </button>
  )
}

/** The page that a nav item stands for. */
export type NavPage = 'home' | 'browse' | 'discover' | 'search' | 'calendar'

/** The nav strip: Home, Browse, Discover, Search, and Calendar while it is on. `current` is the page it is on: that item has the glass
    (Home on the front page, the others when the browse frame is showing their page). */
export function TopNav({ current = 'home' }: { current?: NavPage | null }) {
  const navigate = useNavigate()
  const spot = useSpot()
  const large = useLarge()
  const [calendar] = useCalendarEnabled()
  const [searching, setSearching] = useState(false)
  // The request card of a title picked in the search. It belongs to the page it opened on, so going elsewhere closes it.
  const { pathname } = useLocation()
  const [card, setCard] = useState<{ hit: CardHit; on: string } | null>(null)
  const openCard = (hit: CardHit) => {
    // The search panel goes as the card opens: the button it came from is what the card gives focus back to.
    document.querySelector<HTMLElement>('.hm-nav-btn[aria-label="Search"]')?.focus()
    setCard({ hit, on: pathname })
  }
  // `/` opens the search, or puts the cursor back in its field when it is already open (unless typing somewhere).
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented || isTyping(e.target) || document.querySelector('[role="dialog"][aria-modal="true"], dialog[open]')) return
      e.preventDefault()
      setSearching(true)
      document.querySelector<HTMLInputElement>('.hm-finder input')?.focus()
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [])
  return (
    <>
      <NavStrip current={current}>
        <NavBtn label="Home" icon={<HomeIcon />} goKey="H" aria-current={current === 'home' ? 'page' : undefined} onClick={pathname === '/' ? undefined : () => navigate('/')} />
        <NavBtn label="Browse Libraries" icon={<BrowseIcon />} goKey="L" aria-current={current === 'browse' ? 'page' : undefined} onClick={pathname === '/library' ? undefined : () => navigate('/library')} />
        <NavBtn label="Discover" icon={<DiscoverIcon />} goKey="D" aria-current={current === 'discover' ? 'page' : undefined} onClick={current === 'discover' ? undefined : () => navigate('/discover')} />
        <Popover anchor="screen" label="Search" open={searching} onOpenChange={setSearching} panelStyle={{ '--dx': `${spot.x}px`, '--dy': `${spot.y}px`, '--finder-w': large ? '880px' : '620px', '--finder-h': large ? `${LARGE_LIST}px` : '52vh', '--finder-s': large ? FINDER_SCALE : 1 } as CSSProperties} trigger={({ toggle, open }) => <NavBtn label="Search" icon={<SearchIcon />} aria-haspopup="dialog" aria-expanded={open} aria-current={current === 'search' ? 'page' : undefined} onClick={toggle} />}>
          {(close) => <Finder close={close} onRequest={openCard} />}
        </Popover>
        {calendar && <NavBtn label="Calendar" icon={<CalendarIcon />} goKey="C" aria-current={current === 'calendar' ? 'page' : undefined} onClick={current === 'calendar' ? undefined : () => navigate('/calendar')} />}
      </NavStrip>
      {card?.on === pathname && <RequestCard hit={card.hit} onClose={() => setCard(null)} />}
    </>
  )
}

/** The page's top bar. At phone width it is the phone chrome instead (a flush top bar and the bottom tab strip); the
    page's own padding leaves room for it (HomePage.css). `onBack` puts a Back button in the phone bar's left slot
    instead of the mark. `current` is the nav item of the page (TopNav); null for a page that none of
    them stands for (Watch Party). */
export function TopBar({ onBack, current }: { onBack?: () => void; current?: NavPage | null } = {}) {
  const { Bar } = useChrome()
  const { state } = useAuth()
  const navigate = useNavigate()
  const phone = usePhoneLayout()
  if (phone) return <WindowPhoneChrome onBack={onBack} />
  return (
    <Bar>
      <a className="hm-brand" href="#/" aria-label="kownip home"><KownipWordmark className="brand-name" aria-hidden="true" /><KownipMark className="brand-mark" aria-hidden="true" /></a>
      <TopNav current={current} />
      <div className="hm-tools">
        <WatchPartyWidget />
        <AccountMenu keyboardNavigation
          navigate={navigate}
          onSettings={state.status === 'signedIn' && state.user.is_admin ? () => navigate('/admin') : undefined}
        />
      </div>
    </Bar>
  )
}
