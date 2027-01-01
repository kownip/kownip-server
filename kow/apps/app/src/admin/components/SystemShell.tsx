import { useEffect, useMemo, type ReactNode } from 'react'
import { useNavigate as useAppNavigate } from 'react-router'
import { AccountMenu, NavIcon, PhoneTopBar, Shell, usePhoneLayout, ToastProvider, originLabel, originPath, originTarget, goToOrigin, revealFrom, slideTo, useAcquisition, type ShellItem } from '@kow/shared'
import { PENDING_REQUESTS, useRequests } from '../api/queries/requests'
import { useIssueSummary } from '../api/queries/issues'
import { useSignInApprovals } from '../api/queries/signInProviders'
import { useNavPrimary } from '../hooks/useNavPrimary'
import { adminPath, stripAdminBase, useLocation, useNavigate } from '../router'
import { RestartPrompt } from './RestartPrompt'
import { MORE_SYSTEM } from '../../phone/MorePage'
import { PhoneTabs } from '../../phone/PhoneChrome'
import { LibrarySettingsNav } from './LibrarySettingsNav'
import { PlaybackSettingsNav } from './PlaybackSettingsNav'
import { SettingsNav } from './SettingsNav'
import './SystemShell.css'
import {
  DOWNLOAD_PATH, DOWNLOAD_SETTINGS, DOWNLOAD_VIEWS, JOB_VIEWS, JOBS_PATH, JOBS_SETTINGS, SECURITY_PATH, SECURITY_TABS, SEGMENTS_PATH, LIBRARY_PATH, LIBRARY_SETTINGS, MORE_PATH, navGroups, PLAYBACK_PATH,
  REQUEST_VIEWS, RULE_VIEWS, rulePath, REQUESTS_PATH, REQUESTS_SETTINGS, SECTION_PAGES, type NavItem,
} from './navItems'

/** The counts a page's sub items show. */
interface SubCounts { openIssues: number }

/** Requests' Issues page carries the open issues as its badge. */
const requestViews = ({ openIssues }: SubCounts) =>
  REQUEST_VIEWS.map((view) => (view.id === 'issues' && openIssues > 0 ? { ...view, badge: openIssues, badgeLabel: `${openIssues} open` } : view))

/** The pages that list their other pages and settings under them in the side rail. */
const SUB_NAVS: { page: string; sub: (counts: SubCounts) => ReactNode }[] = [
  { page: LIBRARY_PATH, sub: () => <LibrarySettingsNav /> },
  { page: REQUESTS_PATH, sub: (counts) => <SettingsNav page={REQUESTS_PATH} views={requestViews(counts)} settings={REQUESTS_SETTINGS} /> },
  { page: DOWNLOAD_PATH, sub: () => <SettingsNav page={DOWNLOAD_PATH} views={DOWNLOAD_VIEWS} settings={DOWNLOAD_SETTINGS} /> },
  // Security is a settings page with nothing else: its tabs are its pages.
  { page: SECURITY_PATH, sub: () => <SettingsNav page={SECURITY_PATH} views={SECURITY_TABS} /> },
  { page: JOBS_PATH, sub: () => <SettingsNav page={JOBS_PATH} views={JOB_VIEWS} settings={JOBS_SETTINGS} /> },
  { page: PLAYBACK_PATH, sub: () => <PlaybackSettingsNav /> },
]

const isIn = (pathname: string, page: string) => pathname === page || pathname.startsWith(`${page}/`)

/** The Requests item's badge: the requests that wait for approval and, while its pages are folded (Issues hidden), the
    open issues too, summed, as the side rail shows one count on an item. */
function requestsBadge(waiting: number, openIssues: number, folded: boolean) {
  const issues = folded ? openIssues : 0
  if (waiting + issues === 0) return undefined
  const parts = [waiting > 0 && `${waiting} waiting`, issues > 0 && `${issues} open ${issues === 1 ? 'issue' : 'issues'}`].filter(Boolean)
  return { badge: waiting + issues, badgeLabel: parts.join(', ') }
}

/** The destinations. Pages with their own settings unfold their subnavigation while you are on them, and
    fold them when you leave. `pathname` is the page whose list is unfolded ('' for none). */
const groupsFor = (nav: NavItem[][], pathname: string, openIssues: number, waitingRequests: number, waitingAccounts: number): ShellItem[][] =>
  nav.map((group) =>
    group.map((item) => ({
      to: adminPath(item.to),
      label: item.label,
      icon: <NavIcon name={item.icon} />,
      ...(item.badge === 'issues' && openIssues > 0 && {
        badge: openIssues,
        badgeLabel: `${openIssues} open`,
      }),
      ...(item.badge === 'requests' && requestsBadge(waitingRequests, openIssues, !isIn(pathname, item.to))),
      ...(item.badge === 'approvals' && waitingAccounts > 0 && {
        badge: waitingAccounts,
        badgeLabel: `${waitingAccounts} waiting for approval`,
      }),
      ...SUB_NAVS.filter((nav) => nav.page === item.to).map((nav) => ({
        sub: nav.sub({ openIssues }),
        folded: !isIn(pathname, nav.page),
        leaveSub: true,
      }))[0],
    })),
  )
const MORE = adminPath(MORE_PATH)
/** A settings view's tabs are routes, but one page: moving between them keeps the tab strip, so its glass fades from tab to tab. */
const settingsPrefixes = [LIBRARY_SETTINGS, SECURITY_PATH].map(adminPath)
/** Pages that share one tab strip, one route per tab (Downloads' pages, and the release rules of Requests): kept as one
    page for the same reason. */
const tabGroups = [
  DOWNLOAD_VIEWS.map((view) => adminPath(`${DOWNLOAD_PATH}/${view.id}`)),
  RULE_VIEWS.map((view) => adminPath(rulePath(view.id))),
]
/** The pages under the Segments tab (a series, a title, a file) are pages of their own, not tabs. */
const inSegments = (pathname: string) => pathname.startsWith(`${SEGMENTS_PATH}/`)
const pageKey = (pathname: string) =>
  inSegments(stripAdminBase(pathname)) ? pathname : settingsPrefixes.find((prefix) => pathname.startsWith(`${prefix}/`)) ?? tabGroups.find((group) => group.includes(pathname))?.[0] ?? pathname

function Frame() {
  const navPrimary = useNavPrimary()
  const navigate = useNavigate()
  const appNavigate = useAppNavigate() // outside the portal: Home, search, browse and preferences belong to the app
  const { pathname } = useLocation()
  const acquisition = useAcquisition()
  const nav = useMemo(() => navGroups(acquisition), [acquisition])
  // Only which page you are on matters for the folds, not which of its routes.
  const section = SUB_NAVS.find((sub) => isIn(pathname, sub.page))?.page ?? ''
  // The badge is the only sign of a new issue: asked about every minute and again on each page change.
  const issues = useIssueSummary()
  const { refetch: refetchIssues } = issues
  useEffect(() => { void refetchIssues() }, [pathname, refetchIssues])
  const openIssues = issues.data?.open ?? 0
  // How many requests wait for approval: the Requests page's first section shares this query, asked for every 30 seconds.
  const waitingRequests = useRequests(PENDING_REQUESTS, acquisition).data?.total ?? 0
  // How many accounts wait for approval after an outside sign-in: the Users page's panel shares this query (30 s).
  const waitingAccounts = useSignInApprovals().data?.length ?? 0
  const groups = useMemo(() => groupsFor(nav, section, openIssues, waitingRequests, waitingAccounts), [nav, section, openIssues, waitingRequests, waitingAccounts])
  const adminPrimary = useMemo(() => new Set([...navPrimary].map(adminPath)), [navPrimary])
  // In the phone layout the portal wears the app's phone chrome: the top bar and the app's tab strip (Home, Library),
  // with no tab current. The System pages are one step in from More → Server Settings (`#/more/system`): on a page itself (or one of
  // its own views or settings) Back goes to that list; deeper in (a job of Jobs, a file under Segments) Back goes up to the page.
  const phone = usePhoneLayout()
  const page = nav.flat().find((item) => isIn(pathname, item.to))
  // A page below one of the section's own pages (a downloader under Download → Clients) goes back to that page.
  const parent = page ? (SECTION_PAGES[page.to] ?? []).find((p) => !p.settings && p.to !== page.to && pathname.startsWith(`${p.to}/`)) : undefined
  const ownView = !!page && !parent && (pathname === page.to || (SECTION_PAGES[page.to] ?? []).some((p) => p.to !== page.to && isIn(pathname, p.to)) || tabGroups.some((group) => group.includes(adminPath(pathname))))
  const back = inSegments(pathname)
    ? { label: 'Back to Segments', go: () => navigate(SEGMENTS_PATH) }
    : parent
    ? { label: `Back to ${parent.label}`, go: () => navigate(parent.to) }
    : page && !ownView
    ? { label: `Back to ${page.label}`, go: () => navigate(page.to) }
    : { label: 'Back to Server Settings', go: () => revealFrom(appNavigate, MORE_SYSTEM, 'close') }
  return (
    <Shell
      groups={groups}
      exit={{ href: `#${originPath()}`, label: originLabel(), onSelect: (source) => {
        const target = originTarget()
        if (source === 'keyboard') void goToOrigin(appNavigate, target)
        else void slideTo(appNavigate, target, 'fade')
      } }}
      exitOnEscape
      // Escape steps up from a page below another, as the phone's Back does; from a page itself it leaves the portal.
      up={inSegments(pathname) || parent || (page && !ownView) ? back.go : undefined}
      pageKey={pageKey}
      brandHref="#/"
      brandLabel={originLabel()}
      primary={adminPrimary}
      morePath={MORE}
      phone={(hidden) => phone && <><PhoneTopBar hidden={hidden} onBack={back.go} backLabel={back.label} /><PhoneTabs hidden={hidden} /></>}
      account={
        <AccountMenu
          navigate={appNavigate}
          onSettings={() => navigate('/dashboard')}
        />
      }
    />
  )
}

export function SystemShell() {
  return (
    <ToastProvider>
      <Frame />
      <RestartPrompt />
    </ToastProvider>
  )
}
