import type { ComponentType } from 'react'
import {
  AppsIcon, CalendarIcon, IssuesIcon, JobsIcon, KeyIcon, LockIcon,
  BlocklistIcon, DownloadIcon, HistoryIcon, LibrariesIcon, RequestsIcon, SettingsIcon, LayersIcon, PulseIcon, RadarIcon, RosetteIcon, RulerIcon, ServerIcon, type IconProps,
} from '@kow/shared'

export { ISSUES_PATH, JOBS_PATH, navGroups, NAV_GROUP_LABELS, type NavItem } from '../../systemNav'
import { JOBS_PATH } from '../../systemNav'

export const JOBS_SETTINGS = '/jobs/settings'
/** The Jobs page's other pages: what kownip works on now (`/jobs/activity`) and the timers it runs by itself
    (`/jobs/scheduled`). The page itself is the jobs list. */
export const JOB_VIEWS: SettingsTab[] = [
  { id: 'activity', label: 'Activity', icon: PulseIcon },
  { id: 'scheduled', label: 'Scheduled', icon: CalendarIcon },
]
export const ACTIVITY_PATH = `${JOBS_PATH}/activity`
export const SCHEDULED_PATH = `${JOBS_PATH}/scheduled`
/** The Playback page (the play history), and the settings view its Settings button opens. */
export const PLAYBACK_PATH = '/playback'
export const PLAYBACK_SETTINGS = '/playback/settings'

/** The four destinations in the tab bar above 760px (the 761 to 860px rail); everything else is reached from the More
    screen. */
export const DEFAULT_PRIMARY: string[] = ['/dashboard', '/library', '/requests', '/download']
/** The same four on a server without acquisition. */
export const LIBRARY_PRIMARY: string[] = ['/dashboard', '/library', '/users', '/settings']

/** The admin destinations in the tab bar in the phone layout: Dashboard only, then More. Everything else is reached from
    the More screen; the phone top bar's mark goes back to the app. */
export const PHONE_PRIMARY: string[] = ['/dashboard']

export const MORE_PATH = '/more'

/** The Library page, and the settings view its gear opens. */
export const LIBRARY_PATH = '/library'
export const LIBRARY_SETTINGS = '/library/settings'
/** The metadata server and its keys. */
export const METADATA_SETTINGS = `${LIBRARY_SETTINGS}/metadata`
/** The Segments tab of the Library settings view (skip intro, recap and credits). The pages of a series, a title and a
    file are routes under it. */
export const SEGMENTS_PATH = `${LIBRARY_SETTINGS}/segments`

/** The Requests page, and the settings page its Settings button opens. */
export const REQUESTS_PATH = '/requests'
export const REQUESTS_SETTINGS = '/requests/settings'
/** The Downloads page (the queue), and the settings page its Settings button opens. */
export const DOWNLOAD_PATH = '/download'
export const DOWNLOAD_SETTINGS = '/download/settings'
/** The Downloads page with one grab highlighted, among the other downloads of its request when a request made it. */
export const grabDownloadsPath = (grabId: string) => `${DOWNLOAD_PATH}?grab=${encodeURIComponent(grabId)}`
/** The Downloads page with every download of one request. */
export const requestDownloadsPath = (requestId: string) => `${DOWNLOAD_PATH}?request=${encodeURIComponent(requestId)}`

/** A tab of a page's settings view, or one of a page's other pages: a route under the page, with its icon in the side
    rail. */
export interface SettingsTab { id: string; label: string; icon?: ComponentType<IconProps> }

/** The pages of Requests with the rules that pick a release (`/requests/<id>`), under one tab strip. */
export const RULE_VIEWS = [
  { id: 'profiles', label: 'Profiles', icon: LayersIcon },
  { id: 'formats', label: 'Formats', icon: RosetteIcon },
  { id: 'quality', label: 'Quality', icon: RulerIcon },
] as const satisfies SettingsTab[]
export type RuleView = (typeof RULE_VIEWS)[number]['id']
export const rulePath = (view: RuleView) => `${REQUESTS_PATH}/${view}`

/** The Requests page's other pages, in side rail order: the problems people reported, then the release rules. The page
    itself is the requests. */
export const REQUEST_VIEWS: SettingsTab[] = [
  { id: 'issues', label: 'Issues', icon: IssuesIcon },
  ...RULE_VIEWS,
]

/** The Downloads page's other pages (`/download/<id>`), in side rail order, under one tab strip. The page itself is
    the queue. */
export const DOWNLOAD_VIEWS: SettingsTab[] = [
  { id: 'history', label: 'History', icon: HistoryIcon },
  { id: 'blocklist', label: 'Blocklist', icon: BlocklistIcon },
  { id: 'indexers', label: 'Indexers', icon: RadarIcon },
  { id: 'clients', label: 'Clients', icon: ServerIcon },
]
export const CLIENTS_PATH = `${DOWNLOAD_PATH}/clients`
/** The page of one of kownip's own downloaders (a built-in client). */
export const downloaderPath = (clientId: string) => `${CLIENTS_PATH}/${encodeURIComponent(clientId)}`

/** The Security page: a settings page with a tab for each part, one route each (`/security/<id>`), listed under Security
    in the side rail. Sign-in is how people sign in; Apps are the apps that sign in with kownip; Access keys let other apps
    read the library. */
export const SECURITY_PATH = '/security'
export const SECURITY_TABS: SettingsTab[] = [
  { id: 'signin', label: 'Sign-in', icon: LockIcon },
  { id: 'apps', label: 'Apps', icon: AppsIcon },
  { id: 'keys', label: 'Access Keys', icon: KeyIcon },
]
/** The Networking page: the public URL, HTTPS and the proxies. One page of settings, without tabs. */
export const NETWORK_PATH = '/networking'
export const SECURITY_SIGNIN = `${SECURITY_PATH}/signin`
export const SECURITY_APPS = `${SECURITY_PATH}/apps`
export const ACCESS_KEYS_PATH = `${SECURITY_PATH}/keys`

/** A page of a section, for the phone: its name, icon and route. `settings` marks the section's settings view, which a
    phone opens from a gear on the title row instead of listing it with the others. */
export interface SubPage { label: string; icon: ComponentType<IconProps>; to: string; settings?: boolean }

/** The sections that have pages of their own, by section path. A phone lists the pages without `settings` in a selector
    under the title, and puts the `settings` one behind the gear (SectionNav.tsx). */
export const SECTION_PAGES: Record<string, SubPage[]> = {
  [JOBS_PATH]: [
    { label: 'Jobs', icon: JobsIcon, to: JOBS_PATH },
    ...JOB_VIEWS.map((v) => ({ label: v.label, icon: v.icon ?? JobsIcon, to: `${JOBS_PATH}/${v.id}` })),
    { label: 'Jobs Settings', icon: SettingsIcon, to: JOBS_SETTINGS, settings: true },
  ],
  [PLAYBACK_PATH]: [{ label: 'Play History', icon: HistoryIcon, to: PLAYBACK_PATH }, { label: 'Playback Settings', icon: SettingsIcon, to: PLAYBACK_SETTINGS, settings: true }],
  [LIBRARY_PATH]: [{ label: 'Libraries', icon: LibrariesIcon, to: LIBRARY_PATH }, { label: 'Library Settings', icon: SettingsIcon, to: LIBRARY_SETTINGS, settings: true }],
  [REQUESTS_PATH]: [
    { label: 'Requests', icon: RequestsIcon, to: REQUESTS_PATH },
    ...REQUEST_VIEWS.map((v) => ({ label: v.label, icon: v.icon ?? RequestsIcon, to: `${REQUESTS_PATH}/${v.id}` })),
    { label: 'Requests Settings', icon: SettingsIcon, to: REQUESTS_SETTINGS, settings: true },
  ],
  [DOWNLOAD_PATH]: [
    { label: 'Queue', icon: DownloadIcon, to: DOWNLOAD_PATH },
    ...DOWNLOAD_VIEWS.map((v) => ({ label: v.label, icon: v.icon ?? HistoryIcon, to: `${DOWNLOAD_PATH}/${v.id}` })),
    { label: 'Downloads Settings', icon: SettingsIcon, to: DOWNLOAD_SETTINGS, settings: true },
  ],
  // The tabs of Security are routes of one settings page. The page shows them as its own tab strip (chips on a phone),
  // so no selector lists them; they are here so the shell knows each one is the page itself, not a page below it.
  [SECURITY_PATH]: SECURITY_TABS.map((t) => ({ label: t.label, icon: t.icon ?? LockIcon, to: `${SECURITY_PATH}/${t.id}` })),
}
