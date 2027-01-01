import { useEffect, useState } from 'react'
import { useAuth } from '../api/auth'
import { useAcquisition } from '../api/passkeys'
import { ChevronIcon } from '../icons'
import { ACCOUNT_ITEMS, useSignOut } from './accountItems'
import { Avatar } from './Avatar'
import { Menu, type MenuEntry } from './Menu'

/** The header's account button and its menu, the same in the app and the system portal: the pages of the
    app (Search, Browse, and My Requests while the server has acquisition), then Preferences, Server Settings and Sign Out. `navigate` takes an app path; each side
    says where Server Settings goes (its own routing), and leaving `onSettings` out hides it from someone who cannot
    manage the server. */
export function AccountMenu({ navigate, onSettings, keyboardNavigation }: { navigate: (to: string) => void; onSettings?: () => void; keyboardNavigation?: boolean }) {
  const { state } = useAuth()
  const leave = useSignOut()
  const acquisition = useAcquisition()
  const [navigationHint, setNavigationHint] = useState<boolean | undefined>(undefined)
  useEffect(() => {
    const onHint = (event: Event) => setNavigationHint((event as CustomEvent<boolean>).detail)
    document.addEventListener('kow:go-hints', onHint)
    return () => document.removeEventListener('kow:go-hints', onHint)
  }, [])
  const user = state.status === 'signedIn' ? state.user : null
  const name = user ? user.display_name || user.username : 'Account'
  // The sign-in answer carries only whether the person administers the server; role names need an admin call.
  const role = user?.is_admin ? 'Administrator' : 'Member'
  const items: MenuEntry[] = [
    ...([ACCOUNT_ITEMS.search, ACCOUNT_ITEMS.browse] as const).map((item) => ({ label: item.label, icon: item.icon, shortcut: item === ACCOUNT_ITEMS.browse ? 'L' : undefined, onSelect: () => navigate(item.to) })),
    ...(acquisition ? [{ label: ACCOUNT_ITEMS.requests.label, icon: ACCOUNT_ITEMS.requests.icon, onSelect: () => navigate(ACCOUNT_ITEMS.requests.to) }] : []),
    'separator',
    { label: ACCOUNT_ITEMS.preferences.label, icon: ACCOUNT_ITEMS.preferences.icon, shortcut: ',', onSelect: () => navigate(ACCOUNT_ITEMS.preferences.to) },
    ...(onSettings ? ['separator' as const, { ...ACCOUNT_ITEMS.settings, shortcut: '.', onSelect: onSettings }] : []),
    'separator',
    { ...ACCOUNT_ITEMS.signOut, key: 'sign-out', label: leave.label, disabled: leave.busy, onSelect: leave.signOut },
  ]
  return (
    <>
    <Menu
      label="Account"
      navigationHint={navigationHint}
      openOnFocus={keyboardNavigation}
      returnOnFirstUp={keyboardNavigation}
      triggerClassName="account-btn"
      triggerMaterial="control"
      triggerLabel="Account menu"
      header={
        <>
          <div className="who">
            <span>{name}</span>
            <span className="role">{role}</span>
          </div>
          <div className="sep" role="separator" />
        </>
      }
      items={items}
    >
      <Avatar name={name} />
      {/* Desktop shows the first name and a chevron beside the avatar; at phone width both hide (Avatar.css). */}
      <span className="account-name">{name.split(/\s+/)[0]}</span>
      <ChevronIcon className="account-chev" aria-hidden="true" />
    </Menu>
    {leave.dialog}
    </>
  )
}
