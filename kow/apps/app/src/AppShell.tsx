import { createContext, useContext, useEffect, type ReactNode } from 'react'
import { Outlet, matchPath, useLocation, useNavigate } from 'react-router'
import { ACCOUNT_ITEMS, AccountMenu, BrowseIcon, DiscoverIcon, SearchIcon, Shell, UserIcon, readStored, revealFrom, slideTo, useAuth, useServerInfo, writeStored } from '@kow/shared'
import { loadAdmin } from './adminChunk'
import { ChromeProvider } from './home/chrome'
import { tokensChrome } from './home/TokensChrome'
import { useBackToMore } from './phone/barPages'
import { TopNav } from './home/page/TopBar'
import { WatchPartyWidget } from './watch-party/WatchPartyWidget'
import { LibraryTree } from './libraries/LibraryTree'
import { PhoneChrome } from './phone/PhoneChrome'
import { ACQUISITION_SEEN } from './storageKeys'

/** The header the admin portal gets through `ShellBar`: the same top nav (Home, Browse, Search; `/` opens Search) and the same Watch Party button as the app. No item is marked as the current page. */
export const SYSTEM_BAR = {
  middle: <ChromeProvider value={tokensChrome}><TopNav current={null} /></ChromeProvider>,
  actions: <WatchPartyWidget />,
}

/** Whether the side rail lists My Requests: while the server has acquisition, as in the account menu. Until moss answers after
    a load, what it said the last time decides, so the item does not come in late. */
function useRequestsInRail(): boolean {
  const known = useServerInfo().data?.acquisition
  useEffect(() => { if (known !== undefined) writeStored(ACQUISITION_SEEN, known) }, [known])
  return known ?? readStored(ACQUISITION_SEEN)
}

/** The client's browse frame: the left side rail (Back to home, then Search, Discover, Library with its libraries underneath and My
    Requests, and below a divider Preferences and Server Settings) under the same top nav as Home. Search, Discover, the library pages and My
    Requests sit in it. A phone has no side rail: More opens My Requests there. */
export function AppShell({ children }: { children: ReactNode }) {
  // Inside the layout route the frame is already there and stays mounted from page to page: only the page changes.
  return useContext(InFrame) ? <>{children}</> : <AppFrame>{children}</AppFrame>
}

/** The pages in the browse frame that More opens on a phone: their Back goes to it. */
const UNDER_MORE = /^\/(requests|device|about)(\/|$)/

const InFrame = createContext(false)

/** The route that keeps the frame mounted across Search, Browse, a library and My Requests, so moving between them does
    not rebuild the header and side rail (which flickered). The pages still wrap themselves in `AppShell`, which then
    does nothing. */
export function AppLayout() {
  return <AppFrame><Outlet /></AppFrame>
}

function AppFrame({ children }: { children: ReactNode }) {
  const navigate = useNavigate()
  const { pathname } = useLocation()
  // Browse's libraries show while Browse is where you are (its list or a library) and fold away on Search.
  const browsing = pathname.startsWith('/library')
  const current = browsing ? 'browse' : pathname === '/discover' ? 'discover' : pathname.startsWith('/search') || pathname.startsWith('/discover') ? 'search' : null
  const requests = useRequestsInRail()
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  // Fetch the system chunk while the page is idle, so the swipe into System never waits on the network.
  useEffect(() => {
    if (!admin) return
    const id = window.setTimeout(() => void loadAdmin().catch(() => undefined), 400)
    return () => window.clearTimeout(id)
  }, [admin])
  // Only an admin sees Server Settings; it slides over, and the system chunk is fetched first.
  const openSystem = () => void slideTo(navigate, '/admin/dashboard', 'fade', loadAdmin)
  // On a phone, Library, Search and Discover without a tab of their own are one step in from More.
  const libraryBack = useBackToMore('library')
  const searchBack = useBackToMore('search')
  const discoverBack = useBackToMore('discover')
  // On a phone a library is one step in from the libraries, and My Requests, Sign in a Device and About one step in from More.
  const back = pathname.startsWith('/library/') ? () => void slideTo(navigate, '/library', 'fade')
    : pathname === '/library' ? libraryBack : current === 'search' ? searchBack : current === 'discover' ? discoverBack
    : UNDER_MORE.test(pathname) ? () => revealFrom(navigate, '/more', 'close') : undefined
  return (
    <ChromeProvider value={tokensChrome}>
      <Shell
        groups={[
          [
            { to: '/search', label: 'Search', icon: <SearchIcon /> },
            { to: '/discover', label: 'Discover', icon: <DiscoverIcon /> },
            { to: '/library', label: 'Library', icon: <BrowseIcon />, sub: <LibraryTree />, folded: !browsing },
            ...(requests ? [ACCOUNT_ITEMS.requests] : []),
          ],
          [
            { to: '/preferences', label: 'Preferences', icon: <UserIcon />, onSelect: () => void slideTo(navigate, '/preferences', 'fade') },
            ...(admin ? [{ to: '/admin/dashboard', label: ACCOUNT_ITEMS.settings.label, icon: ACCOUNT_ITEMS.settings.icon, onSelect: openSystem }] : []),
          ],
        ]}
        exit={{ href: '#/', label: 'Back to Home', onSelect: () => void navigate('/') }}
        exitOnEscape
        wide={matchPath('/library/:id', pathname) ? true : pathname === '/discover' ? 'most' : undefined}
        brandHref="#/"
        brandLabel="Back to Home"
        middle={<TopNav current={current} />}
        actions={<WatchPartyWidget />}
        phone={(hidden) => <PhoneChrome hidden={hidden} onBack={back} />}
        account={<AccountMenu navigate={(to) => void slideTo(navigate, to, 'fade')} onSettings={admin ? openSystem : undefined} />}
      >
        <InFrame.Provider value>{children}</InFrame.Provider>
      </Shell>
    </ChromeProvider>
  )
}
