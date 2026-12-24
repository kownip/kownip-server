import { useState, type ReactNode } from 'react'
import { Avatar, ConfirmDialog, DotsIcon, Menu, Pill, useNow, useToast, type MenuEntry } from '@kow/shared'
import { Crumb } from '../../components/Crumb'
import { useUserSignInLinks } from '../../api/queries/signInProviders'
import { useMe, useUpdateUser, useUserPasskeys, type User } from '../../api/queries/users'
import { ago } from '../dashboard/model'
import { refusalFor } from '../usersModel'
import { ResetPasswordDialog } from './ResetPasswordDialog'
import { dateText } from '../../dates'

/** How the user can sign in, as words. `undefined` while the answer is on the way or could not be read: saying "no way
    to sign in" then would be a guess. */
function useSignInMethods(user: User): string | undefined {
  const passkeys = useUserPasskeys(user.id)
  const links = useUserSignInLinks(user.id)
  if (passkeys.isPending || links.isPending || passkeys.isError || links.isError) return undefined
  const providers = [...new Set(links.data.map((l) => l.provider_label || 'An outside account'))]
  const methods = [
    ...(user.has_password ? ['Password'] : []),
    ...(passkeys.data.length > 0 ? ['Passkey'] : []),
    ...providers,
  ]
  return methods.length > 0 ? methods.join(', ') : 'No way to sign in yet'
}

/** The crumb, the avatar, the name with its pills, what we know about the account in one wrapping line, and the actions. */
export function UserHeader({ user, onOpenSignIn }: { user: User; onOpenSignIn: () => void }) {
  const toast = useToast()
  const now = useNow()
  const me = useMe()
  const update = useUpdateUser()
  const methods = useSignInMethods(user)
  const [resetting, setResetting] = useState(false)
  const [disabling, setDisabling] = useState(false)
  const isMe = user.id === me.id

  const enable = () =>
    update.mutate({ id: user.id, patch: { disabled: false } }, {
      onSuccess: () => toast(`Enabled ${user.display_name}.`),
      onError: (error) => toast(refusalFor(error).text),
    })
  const disable = () =>
    update.mutate({ id: user.id, patch: { disabled: true } }, {
      onSuccess: () => { setDisabling(false); toast(`Disabled ${user.display_name}.`) },
      onError: (error) => { setDisabling(false); toast(refusalFor(error).text) },
    })

  const meta: ReactNode[] = [
    <span key="username" className="user-meta-username">@{user.username}</span>,
    ...(user.email ? [<span key="email" className="user-meta-email">{user.email}</span>] : []),
    <span key="joined">Joined <time dateTime={user.created_at}>{dateText(user.created_at)}</time></span>,
    <span key="seen">
      {user.last_seen_at
        ? <>Last active <time dateTime={user.last_seen_at}>{ago(user.last_seen_at, now)}</time></>
        : 'Never signed in'}
    </span>,
    ...(methods ? [<span key="methods">{methods === 'No way to sign in yet' ? methods : `Sign-in: ${methods}`}</span>] : []),
  ]

  const items: MenuEntry[] = [
    { label: 'Create sign-in link', onSelect: onOpenSignIn },
    ...(user.disabled
      ? [{ label: 'Enable user', onSelect: enable }]
      : [{ label: 'Disable user', onSelect: () => setDisabling(true) }]),
  ]

  return (
    <header className="user-head">
      <Crumb to="/users">Users</Crumb>
      <div className="user-head-row">
        <span className="user-avatar"><Avatar name={user.display_name || user.username} /></span>
        <div className="user-head-text">
          <div className="user-head-title">
            <h1>{user.display_name}</h1>
            <div className="user-pills">
              {user.is_admin && <Pill tone="neutral">Admin</Pill>}
              {user.disabled ? <Pill tone="negative">Disabled</Pill> : <Pill tone="positive">Active</Pill>}
              {isMe && <Pill tone="neutral">You</Pill>}
            </div>
          </div>
          <ul className="user-meta" aria-label="About this account">
            {meta.map((item, i) => <li key={i}>{item}</li>)}
          </ul>
        </div>
        <div className="user-head-actions">
          <button type="button" className="btn" onClick={() => setResetting(true)}>
            {user.has_password ? 'Reset password' : 'Set password'}
          </button>
          <Menu label={`Actions for ${user.display_name}`} triggerClassName="icon-btn" triggerLabel={`More actions for ${user.display_name}`} items={items} phoneAlign="end">
            <DotsIcon />
          </Menu>
        </div>
      </div>

      {resetting && (
        <ResetPasswordDialog
          user={user}
          onClose={() => setResetting(false)}
          onSaved={(message) => { setResetting(false); toast(message) }}
        />
      )}
      {disabling && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={`Disable ${user.display_name}?`}
          confirmLabel="Disable"
          pendingLabel="Disabling…"
          pending={update.isPending}
          onConfirm={disable}
          onCancel={() => setDisabling(false)}
        >
          <p>
            {isMe
              ? "This is you. You're signed out here and can't sign in again until another admin enables you."
              : `${user.display_name} is signed out everywhere and can't sign in until you enable them.`}
          </p>
        </ConfirmDialog>
      )}
    </header>
  )
}
