// `#/more`: the phone's More tab. A card for the signed-in person and the server, then the groups of `moreGroups`. `#/more/preferences` and
// `#/more/system` are the Preferences and Server Settings lists, each a screen of its own one step in.
import type { ReactNode } from 'react'
import { Navigate, useNavigate } from 'react-router'
import { ACCOUNT_ITEMS, MoreGroup, NavIcon, MoreScreen, ProfileCard, revealFrom, useAcquisition, useAuth, useServerInfo, useSignOut, type MoreGroupData } from '@kow/shared'
import { loadAdmin } from '../adminChunk'
import { navGroups, NAV_GROUP_LABELS } from '../systemNav'
import { PREFERENCE_LINKS } from '../preferences/PreferencesPage'
import { useBarPages } from './barPages'
import { PAGE_TABS, WindowPhoneChrome, usePhoneLayout } from './PhoneChrome'
import './MorePage.css'

export const MORE_PREFERENCES = '/more/preferences'
export const MORE_SYSTEM = '/more/system'

/** The pages and the actions that the rows of More open. Without `requests` (no acquisition) or `serverSettings` (not an admin) there is no such row. */
export interface MoreActions {
  requests?: () => void
  device: () => void
  preferences: () => void
  serverSettings?: () => void
  about: () => void
  signOut: () => void
}

/** The groups of rows in order, the same as on Profile in the native apps: the pages that are not in the bottom bar, what is the person's own
    (My Requests, Sign in a Device), Settings (Preferences, Server Settings, About), then Sign Out alone. A group without a row is left out. */
export function moreGroups({ pages, signingOut = false, ...actions }: MoreActions & { pages: { key: string; label: string; icon: ReactNode; open: () => void }[]; signingOut?: boolean }): MoreGroupData[] {
  const row = (key: Exclude<keyof MoreActions, 'signOut'>, { label, icon }: { label: string; icon: ReactNode }) => {
    const onSelect = actions[key]
    return onSelect ? [{ key, label, icon, navigates: true, onSelect }] : []
  }
  const groups: MoreGroupData[] = [
    { label: 'Pages', hideLabel: true, items: pages.map(({ key, label, icon, open }) => ({ key, label, icon, navigates: true, onSelect: open })) },
    { label: 'Your Things', hideLabel: true, items: [...row('requests', ACCOUNT_ITEMS.requests), ...row('device', ACCOUNT_ITEMS.device)] },
    { label: 'Settings', items: [...row('preferences', ACCOUNT_ITEMS.preferences), ...row('serverSettings', ACCOUNT_ITEMS.settings), ...row('about', ACCOUNT_ITEMS.about)] },
    { label: 'Account', hideLabel: true, items: [{ key: 'sign-out', label: signingOut ? 'Signing Out…' : ACCOUNT_ITEMS.signOut.label, disabled: signingOut, icon: ACCOUNT_ITEMS.signOut.icon, tone: 'danger', onSelect: actions.signOut }] },
  ]
  return groups.filter((group) => group.items.length > 0)
}

/** The Preferences list: one row per preference page. Keyboard-only pages stay in, as they hold more than keys. */
export function preferenceGroups(go: (to: string) => void): MoreGroupData[] {
  return [{ label: 'Preferences', hideLabel: true, items: PREFERENCE_LINKS.map((link) => ({ key: link.to, label: link.label, icon: link.icon, navigates: true, onSelect: () => go(link.to) })) }]
}

/** The Server Settings list: every system page this server has, in the side rail's groups (Media, Server, Diagnostics). `go` gets the app path. */
export function systemGroups(acquisition: boolean, go: (to: string) => void): MoreGroupData[] {
  return navGroups(acquisition).map((group, n) => ({
    label: NAV_GROUP_LABELS[n] ?? 'More pages',
    items: group.map((item) => ({ key: item.to, label: item.label, icon: <NavIcon name={item.icon} />, navigates: true, onSelect: () => go(`/admin${item.to}`) })),
  }))
}

export function MorePage() {
  const phone = usePhoneLayout()
  const navigate = useNavigate()
  const { state } = useAuth()
  const leave = useSignOut()
  const server = useServerInfo()
  const acquisition = useAcquisition()
  const { available, inBar } = useBarPages()
  if (!phone) return <Navigate to="/" replace />
  const user = state.status === 'signedIn' ? state.user : null
  const admin = !!user?.is_admin
  const name = user ? user.display_name || user.username : 'Account'
  // Each step in comes from the right and each step back leaves to the right, as a drawer does.
  const to = (path: string) => () => revealFrom(navigate, path, 'open')
  const groups = moreGroups({
    pages: available.filter((key) => !inBar.includes(key)).map((key) => ({ ...PAGE_TABS[key], open: to(PAGE_TABS[key].to) })),
    requests: acquisition ? to(ACCOUNT_ITEMS.requests.to) : undefined,
    device: to(ACCOUNT_ITEMS.device.to),
    preferences: to(MORE_PREFERENCES),
    serverSettings: admin ? to(MORE_SYSTEM) : undefined,
    about: to(ACCOUNT_ITEMS.about.to),
    signOut: leave.signOut,
    signingOut: leave.busy,
  })
  return (
    <div className="mo mo--tab">
      <WindowPhoneChrome />
      <main className="mo-main">
        <MoreScreen>
          <ProfileCard name={name} line={[user && user.display_name && user.display_name !== user.username ? `@${user.username}` : undefined, admin ? 'Admin' : 'User'].filter(Boolean).join(' · ')} note={server.data?.name || window.location.host} />
          {groups.map((group) => <MoreGroup key={group.label} group={group} />)}
        </MoreScreen>
        {leave.dialog}
      </main>
    </div>
  )
}

/** `#/more/preferences`: the preference pages as a list, one screen in from More. Back (top left) goes back to More. */
export function MorePreferencesPage() {
  const phone = usePhoneLayout()
  const navigate = useNavigate()
  if (!phone) return <Navigate to="/preferences" replace />
  const back = () => revealFrom(navigate, '/more', 'close')
  return (
    <div className="mo">
      <WindowPhoneChrome onBack={back} />
      <main className="mo-main">
        <MoreScreen title="Preferences">
          {preferenceGroups((to) => revealFrom(navigate, to, 'open')).map((group) => <MoreGroup key={group.label} group={group} />)}
        </MoreScreen>
      </main>
    </div>
  )
}

/** `#/more/system`: the system pages as a list, one screen in from More (an admin only). Back goes back to More; a row
    opens its page in the portal, whose Back returns here. */
export function MoreSystemPage() {
  const phone = usePhoneLayout()
  const navigate = useNavigate()
  const { state } = useAuth()
  const acquisition = useAcquisition()
  if (!phone) return <Navigate to="/admin/dashboard" replace />
  if (state.status === 'signedIn' && !state.user.is_admin) return <Navigate to="/more" replace />
  const back = () => revealFrom(navigate, '/more', 'close')
  return (
    <div className="mo">
      <WindowPhoneChrome onBack={back} />
      <main className="mo-main">
        <MoreScreen title={ACCOUNT_ITEMS.settings.label}>
          {systemGroups(acquisition, (to) => void loadAdmin().catch(() => undefined).then(() => revealFrom(navigate, to, 'open'))).map((group) => <MoreGroup key={group.label} group={group} />)}
        </MoreScreen>
      </main>
    </div>
  )
}
