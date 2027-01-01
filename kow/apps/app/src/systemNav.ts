// The System pages (the admin portal), as data the app itself may read: the portal's side rail and the phone's
// More → Server Settings list are both built from it. Kept outside admin/ so the app can list the pages without loading the
// portal's chunk.
import type { NavIconName } from '@kow/shared'

export const JOBS_PATH = '/jobs'
/** The Issues page. It is a page of Requests; on a server without acquisition (no Requests) it is a side rail item of its
    own, at the same address. */
export const ISSUES_PATH = '/requests/issues'

export interface NavItem {
  icon: NavIconName
  label: string
  to: string
  /** A count shown on the icon. `issues` is the number of open issues; `requests` the requests that wait for
      approval; `approvals` the accounts that wait for approval after an outside sign-in. */
  badge?: 'issues' | 'requests' | 'approvals'
  /** True: only on a server that finds and downloads new media. False: only on a server that does not (a page that
      is under Requests while Requests is there). */
  acquisition?: boolean
}

/** Every destination, in the groups the desktop side rail separates with a divider. A new page is added
    here once: it appears in the side rail and on the phone's More screen without touching the tab bar. */
const NAV_GROUPS: NavItem[][] = [
  [
    { icon: 'dashboard', label: 'Dashboard', to: '/dashboard' },
    { icon: 'insights', label: 'Insights', to: '/insights' },
    { icon: 'libraries', label: 'Library', to: '/library' },
    { icon: 'requests', label: 'Requests', to: '/requests', badge: 'requests', acquisition: true },
    { icon: 'download', label: 'Downloads', to: '/download', acquisition: true },
  ],
  [
    { icon: 'users', label: 'Users', to: '/users', badge: 'approvals' },
    { icon: 'security', label: 'Security', to: '/security' },
    { icon: 'network', label: 'Networking', to: '/networking' },
    { icon: 'playback', label: 'Playback', to: '/playback' },
    { icon: 'settings', label: 'Settings', to: '/settings' },
  ],
  [
    { icon: 'jobs', label: 'Jobs', to: JOBS_PATH },
    { icon: 'issues', label: 'Issues', to: ISSUES_PATH, badge: 'issues', acquisition: false },
    { icon: 'logs', label: 'Logs', to: '/logs' },
    ...(__BUG_REPORTS__ ? [{ icon: 'bug', label: 'Bug reports', to: '/bug-reports' } as const] : []),
  ],
]

/** The groups with the pages this server has (`useAcquisition`). */
export const navGroups = (acquisition: boolean): NavItem[][] => NAV_GROUPS.map((group) => group.filter((item) => item.acquisition === undefined || item.acquisition === acquisition))

/** The names of the groups, in order: the headings of the phone's More screen. A group without a name here is "More pages". */
export const NAV_GROUP_LABELS: string[] = ['Media', 'Server', 'Diagnostics']

