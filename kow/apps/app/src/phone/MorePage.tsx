// `#/more`: the phone's More tab. A card for the signed-in person, then My requests (only with
// acquisition), Settings (Preferences, and System for an admin) and Sign out. `#/more/preferences` and `#/more/system` are the Preferences and System lists, each a
// screen of its own one step in.
import { Navigate, useNavigate } from 'react-router'
import { ACCOUNT_ITEMS, MoreGroup, NavIcon, MoreScreen, ProfileCard, revealFrom, useAcquisition, useAuth, useServerInfo, useSignOut, type MoreGroupData } from '@kow/shared'
import { loadAdmin } from '../adminChunk'
import { navGroups, NAV_GROUP_LABELS } from '../systemNav'
import { PREFERENCE_LINKS } from '../preferences/PreferencesPage'
import { WindowPhoneChrome, usePhoneLayout } from './PhoneChrome'
import './MorePage.css'

export const MORE_PREFERENCES = '/more/preferences'
export const MORE_SYSTEM = '/more/system'

/** The groups of rows in order: My requests alone (without `openRequests` there is none), Settings (Preferences; System for an admin), then Sign out alone. */
export function moreGroups({ admin, openRequests, openPreferences, openSystem, signOut, signingOut = false }: { admin: boolean; openRequests?: () => void; openPreferences: () => void; openSystem: () => void; signOut: () => void; signingOut?: boolean }): MoreGroupData[] {
  return [
    ...(openRequests ? [{ label: 'Requests', hideLabel: true, items: [{ key: 'requests', label: ACCOUNT_ITEMS.requests.label, icon: ACCOUNT_ITEMS.requests.icon, navigates: true, onSelect: openRequests }] }] : []),
    { label: 'Settings', items: [
      { key: 'preferences', label: ACCOUNT_ITEMS.preferences.label, icon: ACCOUNT_ITEMS.preferences.icon, navigates: true, onSelect: openPreferences },
      ...(admin ? [{ key: 'system', label: ACCOUNT_ITEMS.settings.label, icon: ACCOUNT_ITEMS.settings.icon, navigates: true, onSelect: openSystem }] : []),
    ] },
    { label: 'Account', hideLabel: true, items: [{ key: 'sign-out', label: signingOut ? 'Signing out…' : ACCOUNT_ITEMS.signOut.label, disabled: signingOut, icon: ACCOUNT_ITEMS.signOut.icon, navigates: false, tone: 'danger' as const, onSelect: signOut }] },
  ]
}

/** The Preferences list: one row per preference page. Keyboard-only pages stay in, as they hold more than keys. */
export function preferenceGroups(go: (to: string) => void): MoreGroupData[] {
  return [{ label: 'Preferences', hideLabel: true, items: PREFERENCE_LINKS.map((link) => ({ key: link.to, label: link.label, icon: link.icon, navigates: true, onSelect: () => go(link.to) })) }]
}

/** The System list: every system page this server has, in the side rail's groups (Media, Server, Diagnostics). `go` gets the app path. */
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
  if (!phone) return <Navigate to="/" replace />
  const user = state.status === 'signedIn' ? state.user : null
  const admin = !!user?.is_admin
  const name = user ? user.display_name || user.username : 'Account'
  const groups = moreGroups({
    admin,
    // Each step in comes from the right and each step back leaves to the right, as More itself does.
    openRequests: acquisition ? () => revealFrom(navigate, ACCOUNT_ITEMS.requests.to, 'open') : undefined,
    openPreferences: () => revealFrom(navigate, MORE_PREFERENCES, 'open'),
    openSystem: () => revealFrom(navigate, MORE_SYSTEM, 'open'),
    signOut: leave.signOut,
    signingOut: leave.busy,
  })
  // The top bar's mark is Back here, and Back on More always goes Home. More slides out to the right.
  const back = () => revealFrom(navigate, '/', 'close')
  return (
    <div className="mo">
      <WindowPhoneChrome onBack={back} />
      <main className="mo-main">
        <MoreScreen>
          <ProfileCard name={name} line={[user && user.display_name && user.display_name !== user.username ? `@${user.username}` : undefined, admin ? 'Admin' : 'User'].filter(Boolean).join(' · ')} note={server.data?.name} />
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
        <MoreScreen title="System">
          {systemGroups(acquisition, (to) => void loadAdmin().catch(() => undefined).then(() => revealFrom(navigate, to, 'open'))).map((group) => <MoreGroup key={group.label} group={group} />)}
        </MoreScreen>
      </main>
    </div>
  )
}
