import { QueryClientProvider } from '@tanstack/react-query'
import { lazy, Suspense, useEffect, useState } from 'react'
import { Route, Routes, matchPath, useLocation, useNavigate, unstable_HistoryRouter as HistoryRouter, type Location } from 'react-router'
import { AuthPending, AuthProvider, Backdrop, createLayerHistory, createQueryClient, ErrorBoundary, Login, onSessionEnd, openingReady, RequireAuth, ShellBar, ToastProvider, useAuth, usePageForward, useTabletLayout, useTrackOrigin, visibleRailLinks, scrollBehavior } from '@kow/shared'
import { AppLayout, SYSTEM_BAR } from './AppShell'
import { HomePage } from './home/HomePage'
import { NotFoundPage } from './NotFoundPage'
import { RouteScroll } from './routeScroll'
import { AboutPage } from './about/AboutPage'
import { DevicePage } from './preferences/DevicePage'
import { PreferencesPage } from './preferences/PreferencesPage'
import { DiscoverPage } from './discover/DiscoverPage'
import { SearchPage } from './search/SearchPages'
import { LibrariesPage } from './libraries/LibrariesPage'
import { TitlePage } from './title/TitlePages'
import { LibraryPage } from './libraries/LibraryPage'
import { PlayerProvider } from './player/PlayerHost'
import { tokensChrome } from './home/TokensChrome'
import { AdminRoutes, loadAdmin } from './adminChunk'
import { WatchPartyRoot } from './watch-party/session'
import { EventStreamProvider } from './events/EventStream'
import { WatchPartyBridge } from './watch-party/WatchPartyBridge'
import { WatchPartyGate } from './watch-party/WatchPartyGate'
import { JoinPage } from './watch-party/JoinPage'
import { LoginCodePage } from './login/LoginCodePage'
import { AuthorizePage } from './oidc/AuthorizePage'
import { AuthorizeErrorPage } from './oidc/AuthorizeErrorPage'
import { LogoutPage } from './oidc/LogoutPage'
import { SignedOutPage } from './oidc/SignedOutPage'
import { KeyboardTip } from './help/KeyboardTip'
import { BugButton } from './bug-reports/load'
import { MorePage, MorePreferencesPage, MoreSystemPage } from './phone/MorePage'
import { WatchPartyInvitePage, WatchPartyPage, WatchPartySettingsPage, WatchPartySettingsSectionPage } from './watch-party/WatchPartyPage'
import { TitleSheet } from './title/TitleSheet'
import { closeTitle } from './title/transition'
import { forgetHomeCopies } from './home/homeCopy'
import { CalendarPage } from './calendar/CalendarPage'
import { CalendarGate } from './calendar/CalendarGate'
import { MyRequestsPage } from './requests/MyRequestsPage'
import { useCalendarEnabled } from './calendar/settings'
import { usePhoneLayout } from './phone/PhoneChrome'

/** The admin portal is its own chunk: a viewer who never opens /admin never downloads it. Once it is loaded (a
    page transition into it loads it first) it renders at once; otherwise it suspends until it arrives. */
const AdminLazy = lazy(() => loadAdmin().then((component) => ({ default: component })))
function AdminEntry() {
  // Chosen once: if it changed when the chunk arrives, the next route change would mount the whole portal again.
  const [Loaded] = useState(() => AdminRoutes)
  return Loaded ? <Loaded /> : <Suspense fallback={<AuthPending />}><AdminLazy /></Suspense>
}

/** The sign-in page sits outside the gate; everything else needs a signed-in user, admin or not. The admin
    portal does its own gate (it also hosts first-run setup, which cannot be behind a sign-in). */
export function AppRoutes() {
  useTrackOrigin()
  useEffect(() => onSessionEnd(forgetHomeCopies), [])
  const { state } = useAuth()
  const navigate = useNavigate()
  const location = useLocation()
  const { pathname } = location
  const [calendar] = useCalendarEnabled()
  // Home and the sign-in page say it themselves, when they have more to show than a frame. The first-run setup page follows from both.
  const elsewhereNow = state.status !== 'loading' && pathname !== '/' && pathname !== '/login'
  useEffect(() => { if (elsewhereNow) openingReady() }, [elsewhereNow])
  // On a touch screen a title lies over the page it was opened from (the background location): a sheet on a phone, a page of the whole
  // screen on a tablet. The page below keeps rendering, so closing the title finds it as it was. A direct load or a reload has Home
  // underneath. The player's address has no page of its own: a title that the person comes back to from the player keeps the page it had.
  // A title stays what it was opened as until it closes. A phone that turns crosses the phone width, and a tablet's window can be made
  // narrow: the change would mount the title again, which drops its open dialogs and what was typed in them.
  const tablet = useTabletLayout()
  const narrow = usePhoneLayout()
  const look = tablet ? 'page' : narrow ? 'sheet' : 'route'
  const titleOpen = !!matchPath('/title/:id', pathname) || !!matchPath('/discover/:id', pathname)
  const elsewhere = !titleOpen && !matchPath('/watch/:id', pathname)
  const [opensAs, setOpensAs] = useState<'page' | 'sheet' | 'route'>(look)
  if (elsewhere && opensAs !== look) setOpensAs(look)
  const sheet = titleOpen && opensAs !== 'route'
  const [under, setUnder] = useState<Location | null>(null)
  if (elsewhere && under?.key !== location.key) setUnder(location)
  const home: Location = { pathname: '/', search: '', hash: '', state: null, key: 'home' }
  const background = sheet ? under ?? home : location
  // The titles that lie over that page, the one on screen last: a title opened from a title's page comes in over it. `placed`: it does not
  // move in (a load, or Back from the player, which took them all away).
  const [titles, setTitles] = useState<{ at: Location; placed: boolean }[]>([])
  const here = titles.findIndex((t) => t.at.key === location.key)
  if (elsewhere) { if (titles.length) setTitles([]) }
  else if (!titleOpen) { if (titles.some((t) => !t.placed)) setTitles(titles.map((t) => ({ ...t, placed: true }))) }
  else if (here < 0) setTitles([...titles, { at: location, placed: !under }])
  else if (here < titles.length - 1) setTitles(titles.slice(0, here + 1))
  // The title that was just left for this page: a swipe to the left opens it again.
  const [leftTitle, setLeftTitle] = useState<{ path: string; from: string } | null>(null)
  if (titleOpen && under && (leftTitle?.path !== titles[0]?.at.pathname || leftTitle?.from !== under.key)) { if (titles[0]) setLeftTitle({ path: titles[0].at.pathname, from: under.key }) }
  else if (elsewhere && leftTitle && leftTitle.from !== location.key) setLeftTitle(null)
  usePageForward(() => null, elsewhere && tablet && leftTitle ? () => void navigate(leftTitle.path) : undefined)
  const closeSheet = () => closeTitle(navigate, under ? `${under.pathname}${under.search}` : '/')
  useEffect(() => {
    if (state.status !== 'signedIn') return
    let waiting = false
    let timer = 0
    const end = () => {
      if (!waiting) return
      waiting = false
      window.clearTimeout(timer)
      delete document.documentElement.dataset.goHints
      document.dispatchEvent(new CustomEvent('kow:go-hints', { detail: false }))
    }
    const onKey = (event: KeyboardEvent) => {
      const target = event.target instanceof Element ? event.target : null
      if (event.defaultPrevented || event.isComposing || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
          target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])')) { end(); return }
      const key = event.key.toLowerCase()
      if (waiting) {
        const links = visibleRailLinks(document)
        const railLink = /^[1-9]$/.test(key) ? links[Number(key) - 1] : undefined
        end()
        if (railLink) {
          event.preventDefault()
          document.dispatchEvent(new CustomEvent('kow:go-rail', { detail: railLink }))
          return
        }
        const destination = key === 'h' ? '/' : key === 'l' ? '/library' : key === 'd' ? '/discover' : key === 'c' && calendar ? '/calendar' : key === ',' ? '/preferences' : key === '.' && state.user.is_admin ? '/admin/dashboard' : undefined
        if (destination) { event.preventDefault(); void navigate(destination) }
      } else if (key === 'l' && pathname === '/' && !document.querySelector('[role="dialog"], [role="menu"], dialog[open], .pl[data-mode="full"]')) {
        event.preventDefault()
        void navigate('/library')
      } else if (key === 'g' && !document.querySelector('.pl[data-mode="full"]')) {
        event.preventDefault()
        waiting = true
        document.documentElement.dataset.goHints = ''
        document.dispatchEvent(new CustomEvent('kow:go-hints', { detail: true }))
        timer = window.setTimeout(end, 5000)
      }
    }
    document.addEventListener('keydown', onKey, true)
    window.addEventListener('blur', end)
    return () => { document.removeEventListener('keydown', onKey, true); window.removeEventListener('blur', end); end() }
  }, [calendar, navigate, pathname, state])
  useEffect(() => {
    if (state.status !== 'signedIn') return
    const onKey = (event: KeyboardEvent) => {
      const target = event.target instanceof Element ? event.target : null
      if (event.defaultPrevented || event.repeat || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
          (event.key !== ',' && event.key !== '.') ||
          document.querySelector('.pl[data-mode="full"]') ||
          target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])')) return
      if (event.key === '.') {
        if (!state.user.is_admin) return
        event.preventDefault()
        void navigate('/admin/dashboard')
      } else {
        event.preventDefault()
        void navigate('/preferences')
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [navigate, state])
  useEffect(() => {
    const start = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || !['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(event.key) || document.activeElement !== document.body) return
      if (document.querySelector('dialog[open], [role="dialog"], [role="menu"], .pl[data-mode="full"]')) return
      const selector = 'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])'
      const candidates = document.querySelectorAll<HTMLElement>(`main ${selector.replaceAll(', ', ', main ')}`)
      const target = [...candidates].find((element) => !element.closest('[hidden], [inert], [aria-hidden="true"]') && getComputedStyle(element).display !== 'none' && getComputedStyle(element).visibility !== 'hidden')
      if (!target) return
      event.preventDefault()
      target.focus({ preventScroll: true })
      target.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest', inline: 'nearest' })
    }
    document.addEventListener('keydown', start)
    return () => document.removeEventListener('keydown', start)
  }, [])
  return (
    <>
    <Backdrop />
    <RouteScroll at={background} />
    {/* A render error on one screen shows the error panel there; going to another route clears it. */}
    <ErrorBoundary resetKey={background.pathname}>
    <Routes location={background}>
      <Route path="login" element={<Login home="/" setupPath="/admin/setup" />} />
      <Route path="login/code/:code?" element={<LoginCodePage />} />
      <Route path="authorize/:id" element={<AuthorizePage />} />
      <Route path="authorize-error" element={<AuthorizeErrorPage />} />
      <Route path="signed-out" element={<SignedOutPage />} />
      <Route path="logout/:id" element={<RequireAuth><LogoutPage /></RequireAuth>} />
      <Route path="about" element={<RequireAuth><AboutPage /></RequireAuth>} />
      <Route path="device/:code?" element={<RequireAuth><ToastProvider><DevicePage /></ToastProvider></RequireAuth>} />
      <Route path="admin/*" element={<AdminEntry />} />
      <Route path="preferences/:section?" element={<RequireAuth><ToastProvider><PreferencesPage /></ToastProvider></RequireAuth>} />
      <Route element={<RequireAuth><ToastProvider><AppLayout /></ToastProvider></RequireAuth>}>
        <Route path="search" element={<SearchPage />} />
        <Route path="discover" element={<DiscoverPage />} />
        <Route path="requests" element={<MyRequestsPage />} />
        <Route path="library" element={<LibrariesPage />} />
        <Route path="library/:id" element={<LibraryPage />} />
        <Route path="*" element={<NotFoundPage />} />
      </Route>
      <Route path="/" element={<RequireAuth><ToastProvider><HomePage chrome={tokensChrome} /></ToastProvider></RequireAuth>} />
      <Route path="title/:id" element={<RequireAuth><ToastProvider><TitlePage /></ToastProvider></RequireAuth>} />
      <Route path="discover/:id" element={<RequireAuth><ToastProvider><TitlePage discovery /></ToastProvider></RequireAuth>} />
      <Route path="calendar" element={<RequireAuth><ToastProvider><CalendarGate><CalendarPage /></CalendarGate></ToastProvider></RequireAuth>} />
      <Route path="watch-party" element={<RequireAuth><ToastProvider><WatchPartyGate><WatchPartyPage /></WatchPartyGate></ToastProvider></RequireAuth>} />
      <Route path="watch-party/invite" element={<RequireAuth><ToastProvider><WatchPartyGate><WatchPartyInvitePage /></WatchPartyGate></ToastProvider></RequireAuth>} />
      <Route path="watch-party/settings" element={<RequireAuth><ToastProvider><WatchPartyGate><WatchPartySettingsPage /></WatchPartyGate></ToastProvider></RequireAuth>} />
      <Route path="watch-party/settings/:section" element={<RequireAuth><ToastProvider><WatchPartyGate><WatchPartySettingsSectionPage /></WatchPartyGate></ToastProvider></RequireAuth>} />
      <Route path="more" element={<RequireAuth><ToastProvider><MorePage /></ToastProvider></RequireAuth>} />
      <Route path="more/preferences" element={<RequireAuth><MorePreferencesPage /></RequireAuth>} />
      <Route path="more/system" element={<RequireAuth><MoreSystemPage /></RequireAuth>} />
      <Route path="watch-party/:code" element={<RequireAuth><ToastProvider><WatchPartyGate><JoinPage /></WatchPartyGate></ToastProvider></RequireAuth>} />
      <Route path="watch/:id" element={<RequireAuth><div /></RequireAuth>} />
    </Routes>
    {/* A phone has one sheet, which shows the title of the address. A tablet has a page for each title. */}
    {sheet && (opensAs === 'page' ? titles : titles.slice(-1)).map(({ at, placed }) => (
      <Routes key={opensAs === 'page' ? at.key : 'sheet'} location={opensAs === 'page' ? at : location}>
        {[false, true].map((discovery) => <Route key={String(discovery)} path={discovery ? 'discover/:id' : 'title/:id'} element={<RequireAuth><ToastProvider><TitleSheet discovery={discovery} page={opensAs === 'page'} placed={placed} onClose={closeSheet} /></ToastProvider></RequireAuth>} />)}
      </Routes>
    ))}
    </ErrorBoundary>
    </>
  )
}

export function App() {
  const [client] = useState(createQueryClient)
  // The address is in the hash, and Back closes an open dialog before it leaves the page.
  const [history] = useState(createLayerHistory)
  return (
    <QueryClientProvider client={client}>
      <AuthProvider>
        <EventStreamProvider>
          <HistoryRouter history={history} useTransitions={false}>
            <WatchPartyRoot>
              <PlayerProvider>
                {/* The phone top bar's right slot (the account menu; on a phone Watch Party is on the More page) and the header's middle and actions, for the app and the admin portal alike. */}
                <ShellBar.Provider value={SYSTEM_BAR}><WatchPartyBridge><AppRoutes /></WatchPartyBridge></ShellBar.Provider>
                <KeyboardTip />
                {/* After KeyboardTip: its place depends on the `?` button (BugReports.css). */}
                {__BUG_REPORTS__ && BugButton && <ErrorBoundary fallback={() => null}><Suspense><BugButton /></Suspense></ErrorBoundary>}
              </PlayerProvider>
            </WatchPartyRoot>
          </HistoryRouter>
        </EventStreamProvider>
      </AuthProvider>
    </QueryClientProvider>
  )
}
