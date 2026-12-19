import { lazy, Suspense } from 'react'
import { Navigate as AppNavigate, Route, Routes, useLocation, useParams, useSearchParams } from 'react-router'
import { RequireAuth, useAcquisition, useServerInfo } from '@kow/shared'
import { useAdminRoot } from './adminRoot'
import { RecentSignInProvider } from './api/recentSignIn'
import { SystemShell } from './components/SystemShell'
import { Dashboard } from './pages/Dashboard'
import { History } from './pages/insights/History'
import { Insights } from './pages/insights/Insights'
import { Jobs } from './pages/Jobs'
import { JobPage } from './pages/JobPage'
import { Activity } from './pages/activity/Activity'
import { TaskPage } from './pages/TaskPage'
import { Libraries } from './pages/Libraries'
import { More } from './pages/More'
import { JobsSettings, PlaybackSettings, Settings } from './pages/Settings'
import { SegmentsSeries } from './pages/SegmentsSeries'
import { SegmentsFile, SegmentsItem } from './pages/SegmentsFile'
import { Setup } from './pages/Setup'
import { Users } from './pages/Users'
import { UserPage } from './pages/user/UserPage'
import { ScheduledJobs } from './pages/ScheduledJobs'
import { Issues } from './pages/Issues'
import { Logs } from './pages/Logs'
import { Download } from './pages/Download'
import { DownloadSettings } from './pages/DownloadSettings'
import { DownloaderPage } from './pages/downloader/DownloaderPage'
import { Requests } from './pages/Requests'
import { RequestSettings } from './pages/RequestSettings'
import { ReleaseRules } from './pages/ReleaseRules'
import { Placeholder } from './pages/Placeholder'
import {
  ACCESS_KEYS_PATH, ACTIVITY_PATH, ISSUES_PATH, LIBRARY_SETTINGS, PLAYBACK_PATH, PLAYBACK_SETTINGS, REQUESTS_SETTINGS, RULE_VIEWS, SECURITY_APPS, SECURITY_SIGNIN, SEGMENTS_PATH,
} from './components/navItems'
import { Navigate, libraryPath } from './router'

function ToLibrary() {
  return <AppNavigate to={libraryPath(useParams().id ?? '')} replace />
}

/** An old History link keeps its filters on the Playback page. */
function ToPlayback() {
  return <Navigate to={`${PLAYBACK_PATH}${useLocation().search}`} replace />
}

/** The Playback page is the play history. An old link to a settings tab (`/playback?area=transcoding`) opens the
    settings view. */
function PlaybackPage() {
  const { search } = useLocation()
  const params = new URLSearchParams(search)
  const area = params.get('area')
  if (area) {
    params.delete('area')
    return <Navigate to={`${PLAYBACK_SETTINGS}/${area}${params.size ? `?${params}` : ''}`} replace />
  }
  return <History />
}

/** The first page of the release rules, where a link to a page that is gone (the release search) lands. */
const RELEASE_RULES = '/requests/profiles'

/** Where each tab of the release rules lives now. They were tabs of the Requests settings, and of a page of their own. */
const RULE_MOVES: Record<string, string> = { profiles: RELEASE_RULES, formats: '/requests/formats', sizes: '/requests/quality' }

/** Where each tab of the old Acquisition page lives now. */
const ACQUISITION_MOVES: Record<string, string> = {
  ...RULE_MOVES,
  naming: '/library/settings/naming',
  indexers: '/download/indexers',
  clients: '/download/clients',
  search: RELEASE_RULES,
  activity: '/download/history',
  requests: '/requests',
}

/** The old Acquisition page (`/acquisition?area=…`): a link to it opens the page that has the tab now. */
function FromAcquisition() {
  const area = useSearchParams()[0].get('area') ?? 'profiles'
  return <Navigate to={ACQUISITION_MOVES[area] ?? RELEASE_RULES} replace />
}

/** The old Releases page and its pages (`/releases`, `/releases/sizes`, `/releases/settings/sizes`): the release search
    is gone, and the rules are pages of Requests now. */
function FromReleases() {
  const last = (useParams()['*'] ?? '').split('/').filter(Boolean).pop()
  return <Navigate to={RULE_MOVES[last ?? ''] ?? RELEASE_RULES} replace />
}

/** The old tabs of the Requests settings: the rules are pages of Requests now, and General is the settings page. What
    follows the tab and the query stay. */
function FromRequestSettings() {
  const [tab = '', ...rest] = (useParams()['*'] ?? '').split('/').filter(Boolean)
  const { search } = useLocation()
  const page = RULE_MOVES[tab]
  return <Navigate to={`${page ? [page, ...rest].join('/') : REQUESTS_SETTINGS}${search}`} replace />
}

/** The old settings view of Download (`/download/settings/<tab>`): its tabs are pages of their own now. */
function FromOldSettings({ page, first }: { page: string; first: string }) {
  return <Navigate to={`${page}/${useParams().area ?? first}`} replace />
}

/** The old Segments page and the pages under it (`/segments/files/<id>`): all are under the Library settings now. */
function FromSegments() {
  const rest = useParams()['*'] ?? ''
  const { search } = useLocation()
  return <Navigate to={`${SEGMENTS_PATH}${rest && rest !== 'settings' ? `/${rest}` : ''}${search}`} replace />
}

/** The old Issues page and what is under it (`/issues?…`): Issues is a page of Requests now. The query stays. */
function FromIssues() {
  const rest = useParams()['*'] ?? ''
  const { search } = useLocation()
  return <Navigate to={`${ISSUES_PATH}${rest ? `/${rest}` : ''}${search}`} replace />
}

/** Where each page of the old Apps page (`/apps/<page>`) lives now. The apps themselves are `/apps`. */
const APPS_MOVES: Record<string, string> = {
  keys: ACCESS_KEYS_PATH,
  strm: `${LIBRARY_SETTINGS}/sharing`,
  webdav: `${LIBRARY_SETTINGS}/sharing`,
  mount: `${LIBRARY_SETTINGS}/sharing`,
}

/** The old Apps page and its pages: the apps and the access keys are tabs of Security now, and the .strm export, WebDAV
    and Local mount are the Sharing tab of the Library settings. The query stays. */
function FromApps() {
  const first = (useParams()['*'] ?? '').split('/')[0] ?? ''
  const { search } = useLocation()
  return <Navigate to={`${APPS_MOVES[first] ?? SECURITY_APPS}${search}`} replace />
}

/** A page that moved to one address: the query stays (`/settings/signin?setting=…`). */
function MovedTo({ to }: { to: string }) {
  return <Navigate to={`${to}${useLocation().search}`} replace />
}

/** The old Developer page (`/developer?area=…`): its API and Diagnostics tabs are tabs of Settings now. */
function FromDeveloper() {
  const area = useSearchParams()[0].get('area') === 'diagnostics' ? 'diagnostics' : 'api'
  return <Navigate to={`/settings?area=${area}`} replace />
}

/** The bug reports for testers: not in a release, so loaded apart from the portal. */
const BugReports = __BUG_REPORTS__ ? lazy(() => import('./pages/BugReports')) : null
const BugReport = __BUG_REPORTS__ ? lazy(() => import('./pages/BugReport')) : null
const BUG_REPORT_ROUTES = BugReports && BugReport && (
  <>
    <Route path="bug-reports" element={<Suspense><BugReports /></Suspense>} />
    <Route path="bug-reports/:id" element={<Suspense><BugReport /></Suspense>} />
  </>
)

/** The pages that find and download new media. */
const ACQUISITION_ROUTES = (
  <>
    <Route path="requests" element={<Requests />} />
    {RULE_VIEWS.map((view) => <Route key={view.id} path={`requests/${view.id}`} element={<ReleaseRules view={view.id} />} />)}
    <Route path="requests/settings" element={<RequestSettings />} />
    <Route path="requests/settings/*" element={<FromRequestSettings />} />
    <Route path="releases/*" element={<FromReleases />} />
    <Route path="download" element={<Download />} />
    <Route path="download/history" element={<Download view="history" />} />
    <Route path="download/blocklist" element={<Download view="blocklist" />} />
    <Route path="download/indexers" element={<Download view="indexers" />} />
    <Route path="download/clients" element={<Download view="clients" />} />
    <Route path="download/clients/:id" element={<DownloaderPage />} />
    {/* The old page of every built-in client: each downloader has its own page under Clients now. */}
    <Route path="download/downloader" element={<Navigate to="/download/clients" replace />} />
    <Route path="download/settings" element={<DownloadSettings />} />
    <Route path="download/settings/:area" element={<FromOldSettings page="/download" first="indexers" />} />
    <Route path="acquisition" element={<FromAcquisition />} />
  </>
)

/** A server's answer decides whether the pages above exist, so until it arrives their address is not yet wrong. */
function NotFound() {
  return useServerInfo().isPending ? null : <Placeholder title="Not found" />
}

/** The pages behind the shell, once the gate has let an admin in. A change that needs a recent sign-in asks
    "Confirm it's you" from here. */
export function AdminPages() {
  const acquisition = useAcquisition()
  return (
    <RecentSignInProvider>
      <Routes>
        <Route element={<SystemShell />}>
          <Route index element={<Navigate to="/dashboard" replace />} />
          <Route path="dashboard" element={<Dashboard />} />
          <Route path="insights" element={<Insights />} />
          {/* The play history is the Playback page now; its settings are behind the Settings button. */}
          <Route path="history" element={<ToPlayback />} />
          <Route path="library" element={<Libraries />} />
          <Route path="library/settings" element={<Navigate to="/library/settings/defaults" replace />} />
          <Route path="library/settings/:area" element={<Settings scope="library" />} />
          <Route path="library/settings/segments/series/:id" element={<SegmentsSeries />} />
          <Route path="library/settings/segments/items/:id" element={<SegmentsItem />} />
          <Route path="library/settings/segments/files/:id" element={<SegmentsFile />} />
          <Route path="libraries" element={<Navigate to="/library" replace />} />
          {/* A library's page is the app's; an old portal link goes there. */}
          <Route path="libraries/:id" element={<ToLibrary />} />
          <Route path="jobs" element={<Jobs />} />
          <Route path="jobs/activity" element={<Activity />} />
          <Route path="jobs/scheduled" element={<ScheduledJobs />} />
          <Route path="jobs/settings" element={<JobsSettings />} />
          <Route path="jobs/:id" element={<JobPage />} />
          {/* The task queue is the Activity page of Jobs now. */}
          <Route path="queue" element={<MovedTo to={ACTIVITY_PATH} />} />
          <Route path="tasks/:id" element={<TaskPage />} />
          <Route path="settings" element={<Settings />} />
          {/* Sign-in is a tab of Security now; `/settings?area=signin` goes there from the Settings page. */}
          <Route path="settings/signin" element={<MovedTo to={SECURITY_SIGNIN} />} />
          <Route path="security" element={<MovedTo to={SECURITY_SIGNIN} />} />
          <Route path="security/:area" element={<Settings scope="security" />} />
          <Route path="networking" element={<Settings scope="network" />} />
          <Route path="playback" element={<PlaybackPage />} />
          <Route path="playback/settings" element={<Navigate to={`${PLAYBACK_SETTINGS}/playback`} replace />} />
          <Route path="playback/settings/:area" element={<PlaybackSettings />} />
          <Route path="segments/*" element={<FromSegments />} />
          <Route path="users" element={<Users />} />
          <Route path="users/:id" element={<UserPage />} />
          <Route path="apps/*" element={<FromApps />} />
          {acquisition && ACQUISITION_ROUTES}
          {/* Issues is a page of Requests. It is there without acquisition too: people report problems with titles then. */}
          <Route path="requests/issues" element={<Issues />} />
          <Route path="issues/*" element={<FromIssues />} />
          <Route path="logs" element={<Logs />} />
          {__BUG_REPORTS__ && BUG_REPORT_ROUTES}
          {/* The Developer page's tabs are tabs of Settings now. */}
          <Route path="developer" element={<FromDeveloper />} />
          <Route path="more" element={<More />} />
          <Route path="*" element={<NotFound />} />
        </Route>
      </Routes>
    </RecentSignInProvider>
  )
}

/** The admin portal, for the app to mount at `admin/*`. Sign-in is the app's own page; first-run setup sits
    outside the gate, and everything else needs an admin. */
export function AdminRoutes() {
  useAdminRoot()
  return (
    <Routes>
      <Route path="setup" element={<Setup />} />
      <Route path="*" element={<RequireAuth admin><AdminPages /></RequireAuth>} />
    </Routes>
  )
}
