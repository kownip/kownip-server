import type { User } from '../../api/queries/users'

/** The tabs of a user's page, in order. The open one is in the address (`?tab=access`); Overview has no parameter. */
export const USER_TABS = [
  { id: 'overview', label: 'Overview' },
  { id: 'profiles', label: 'Profiles' },
  { id: 'access', label: 'Access & Limits' },
  { id: 'sign-in', label: 'Sign-in' },
  { id: 'activity', label: 'Activity' },
  { id: 'downloads', label: 'Downloads' },
  { id: 'preferences', label: 'Preferences' },
] as const

export type UserTabId = (typeof USER_TABS)[number]['id']
export const isUserTab = (id: string | null): id is UserTabId => USER_TABS.some((t) => t.id === id)

/** The address of a user's page, for `Link` and `useNavigate` of the portal. */
export const userPath = (id: string, tab: UserTabId = 'overview') =>
  `/users/${encodeURIComponent(id)}${tab === 'overview' ? '' : `?tab=${tab}`}`

/** What every tab gets. */
export interface UserTabProps { user: User }
