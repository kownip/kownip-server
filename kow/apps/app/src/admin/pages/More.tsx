import { Navigate as AppNavigate, useNavigate as useAppNavigate } from 'react-router'
import { ACCOUNT_ITEMS, MoreGroup, MoreScreen, NavIcon, ProfileCard, slideTo, useAcquisition, useAuth, usePhoneLayout, useSignOut, type MoreGroupData } from '@kow/shared'
import { navGroups, NAV_GROUP_LABELS, type NavItem } from '../components/navItems'
import { useNavPrimary } from '../hooks/useNavPrimary'
import { useNavigate } from '../router'
import './More.css'

/** The groups of the admin More screen: every destination without a tab (all but Dashboard), grouped as the side rail
    groups them, then My requests (only with `requests`) and Preferences, then Sign out. Built from `nav` (`navGroups`), so a new page shows up here by itself. */
export function adminMoreGroups(nav: NavItem[][], primary: ReadonlySet<string>, { go, requests, preferences, signOut, signingOut = false }: { go: (to: string) => void; requests?: () => void; preferences: () => void; signOut: () => void; signingOut?: boolean }): MoreGroupData[] {
  const row = (item: NavItem) => ({ key: item.to, label: item.label, icon: <NavIcon name={item.icon} />, navigates: true, onSelect: () => go(item.to) })
  return [
    ...nav.map((group, n) => ({ label: NAV_GROUP_LABELS[n] ?? 'More pages', items: group.filter((item) => !primary.has(item.to)).map(row) }))
      .filter((group) => group.items.length > 0),
    { label: 'You', items: [
      ...(requests ? [{ key: 'requests', label: ACCOUNT_ITEMS.requests.label, icon: ACCOUNT_ITEMS.requests.icon, navigates: true, onSelect: requests }] : []),
      { key: 'preferences', label: ACCOUNT_ITEMS.preferences.label, icon: ACCOUNT_ITEMS.preferences.icon, navigates: true, onSelect: preferences },
    ] },
    { label: 'Account', hideLabel: true, items: [{ key: 'sign-out', label: signingOut ? 'Signing out…' : ACCOUNT_ITEMS.signOut.label, disabled: signingOut, icon: ACCOUNT_ITEMS.signOut.icon, tone: 'danger' as const, onSelect: signOut }] },
  ]
}

/** The phone's More screen in the admin portal, drawn like the client's More: a profile card, then the grouped list. */
export function More() {
  const navigate = useNavigate()
  const appNavigate = useAppNavigate() // My requests and Preferences belong to the app, outside the portal
  const navPrimary = useNavPrimary()
  const acquisition = useAcquisition()
  // On a phone the pages that have a tab are left out; from 761px up the list has every page, as before.
  const phone = usePhoneLayout()
  const primary = phone ? navPrimary : new Set<string>()
  const { state } = useAuth()
  const leave = useSignOut()
  const user = state.status === 'signedIn' ? state.user : null
  const name = user ? user.display_name || user.username : 'Account'
  // A phone has the app's More → System list instead (the portal wears the app's tab strip there).
  if (phone) return <AppNavigate to="/more/system" replace />
  const groups = adminMoreGroups(navGroups(acquisition), primary, {
    go: (to) => navigate(to),
    requests: acquisition ? () => void slideTo(appNavigate, ACCOUNT_ITEMS.requests.to, 'back') : undefined,
    preferences: () => void slideTo(appNavigate, '/preferences', 'back'),
    signOut: leave.signOut,
    signingOut: leave.busy,
  })
  return (
    <div className="admin-more">
      <MoreScreen>
        <ProfileCard name={name} line={user ? `@${user.username} · Admin` : 'Admin'} />
        {groups.map((group) => <MoreGroup key={group.label} group={group} />)}
      </MoreScreen>
      {leave.dialog}
    </div>
  )
}
