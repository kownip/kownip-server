import { useEffect } from 'react'
import { useLocation, type NavigateFunction } from 'react-router'
import { pageIndex } from './layerHistory'

/** The last page seen outside Preferences and System, so their "Back to ..." link returns there (a library, a title,
    Home) rather than always to Home. Kept in memory: a reload starts from Home again. */
let origin = '/'
/** The history position of that page (-1 when unknown, as after a reload), so leaving can step back instead of pushing. */
let originIdx = -1
/** What a page calls itself, where its path does not say (a title page is a Show or a Movie). */
const named = new Map<string, string>()

const inside = (pathname: string) => pathname.startsWith('/preferences') || pathname.startsWith('/admin') || pathname.startsWith('/login')

/** What a path is called in "Back to ...". */
function nameOf(path: string) {
  const pathname = path.split('?')[0]!
  if (pathname === '/') return 'Home'
  if (pathname === '/discover') return 'Discover'
  if (pathname.startsWith('/search')) return 'Search'
  if (pathname === '/library') return 'Browse'
  if (pathname.startsWith('/library/')) return 'Library'
  if (pathname.startsWith('/title/') || pathname.startsWith('/discover/')) return 'Title'
  if (pathname === '/requests') return 'My Requests'
  return 'app'
}

/** Is the history entry before this one a page of the app? The router numbers its entries from 0 in `history.state.idx` (`pageIndex` leaves out those of open dialogs), and the
    number survives a reload. `history.length` also counts what the tab showed before the app (another site, the new tab page),
    so a step back by it can leave the app. An entry without a number (an address typed over the app's) counts as the first. */
export const cameFromApp = () => (pageIndex() ?? 0) > 0

/** Leaves a page: back to the page of the app that led here, else to `to` in this page's place. The one way to go back:
    a plain `navigate(-1)` leaves the app when the page was opened by a link. */
export const goBack = (navigate: NavigateFunction, to: string) => (cameFromApp() ? navigate(-1) : navigate(to, { replace: true }))

/** Call once under the router: remembers each page that is not Preferences, System or sign-in. */
export function useTrackOrigin() {
  const { pathname, search } = useLocation()
  useEffect(() => {
    if (!inside(pathname)) {
      origin = pathname + search
      originIdx = pageIndex() ?? -1
    }
  }, [pathname, search])
}

/** A page names itself for "Back to ..." (the title page: Show or Movie). */
export function useOriginName(name: string) {
  const { pathname, search } = useLocation()
  useEffect(() => { named.set(pathname + search, name) }, [pathname, search, name])
}

/** Where "Back to ..." goes: the page the person was on before Preferences or System. */
export const originPath = () => origin
/** The words after "Back to": the page's name, such as Home, Search, Show or Library. */
export const originLabel = () => `Back to ${named.get(origin) ?? nameOf(origin)}`
/** How to get there: a number of steps back in history when the page is still behind us (so the browser's forward
    leads back into Preferences or System instead of the route growing), otherwise its path. */
export function originTarget(): string | number {
  const idx = pageIndex()
  return idx !== undefined && originIdx >= 0 && idx > originIdx ? originIdx - idx : origin
}
/** Leaves to where `originTarget` points: a step count goes through history, a path is navigated to. */
export const goToOrigin = (navigate: NavigateFunction, target: string | number) => (typeof target === 'number' ? navigate(target) : navigate(target))
