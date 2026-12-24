import { useState } from 'react'
import { ConfirmDialog, Pill, SkeletonBar, ErrorPanel, useToast } from '@kow/shared'
import { useDeleteUserPasskey, useUserPasskeys, type Passkey, type User } from '../../api/queries/users'
import { Rows } from '../../components/Rows'
import { FormNotice } from '../../components/ModalForm'
import { Card, CardEmpty, Item } from '../insights/InsightsParts'
import { SignInLink } from '../SignInLink'
import { UserSignInLinks } from '../UserSignInLinks'
import { removalText } from '../signInProvidersModel'
import { ResetPasswordDialog } from './ResetPasswordDialog'
import type { UserTabProps } from './userTabs'
import { dateText } from '../../dates'
import '../Users.css'
import './SignInTab.css'


function PasswordCard({ user }: { user: User }) {
  const [open, setOpen] = useState(false)
  const toast = useToast()
  return (
    <Card title="Password">
      <div className="si-row">
        <p className="si-text">
          {user.has_password
            ? 'This user has a password.'
            : 'This user has no password. They sign in with a passkey, an outside account or a sign-in link.'}
        </p>
        <button type="button" className="btn" onClick={() => setOpen(true)}>{user.has_password ? 'Reset password' : 'Set password'}</button>
      </div>
      {open && <ResetPasswordDialog user={user} onClose={() => setOpen(false)} onSaved={(message) => { setOpen(false); toast(message) }} />}
    </Card>
  )
}

function SignInLinkCard({ user }: { user: User }) {
  return (
    <Card title="Sign-in link">
      {user.disabled ? (
        <FormNotice tone="warning">This account is disabled. Enable it to create a sign-in link.</FormNotice>
      ) : (
        <SignInLink user={user} />
      )}
    </Card>
  )
}

function PasskeysCard({ user }: { user: User }) {
  const passkeysQ = useUserPasskeys(user.id)
  const remove = useDeleteUserPasskey(user.id)
  const toast = useToast()
  const [asking, setAsking] = useState<Passkey | null>(null)
  const [error, setError] = useState<string>()
  const keys = passkeysQ.data ?? []

  const confirm = (key: Passkey) => {
    setError(undefined)
    remove.mutate(key.id, {
      onSuccess: () => { setAsking(null); toast(`Removed ${key.name}.`) },
      onError: (e) => { setAsking(null); setError(removalText(e)) },
    })
  }

  return (
    <Card title="Passkeys">
      {passkeysQ.isPending ? (
        <div aria-label="Loading passkeys"><SkeletonBar width={220} /></div>
      ) : passkeysQ.isError && !passkeysQ.data ? (
        <ErrorPanel error={passkeysQ.error} title="Could not load passkeys" onRetry={() => void passkeysQ.refetch()} />
      ) : keys.length === 0 ? (
        <CardEmpty>This user has no passkeys.</CardEmpty>
      ) : (
        <Rows label="Passkeys">
          {keys.map((key) => (
            <Item
              key={key.id}
              name={key.name}
              badge={key.backup_state ? <Pill>Synced</Pill> : undefined}
              desc={`Added ${dateText(key.created_at)} · ${key.last_used_at ? `Last used ${dateText(key.last_used_at)}` : 'Never used'}`}
              end={<button type="button" className="btn" aria-label={`Remove passkey ${key.name}`} onClick={() => setAsking(key)}>Remove</button>}
            />
          ))}
        </Rows>
      )}
      {error && <p className="mform-error" role="alert">{error}</p>}
      {asking && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={`Remove the passkey ${asking.name}?`}
          confirmLabel="Remove"
          pendingLabel="Removing…"
          pending={remove.isPending}
          onConfirm={() => confirm(asking)}
          onCancel={() => setAsking(null)}
        >
          <p>{user.display_name} can no longer sign in with this passkey. If it is their only way to sign in, they are locked out until you give them a sign-in link or set a password.</p>
        </ConfirmDialog>
      )}
    </Card>
  )
}

export function SignInTab({ user }: UserTabProps) {
  return (
    <div className="user-cards">
      <div className="user-cards-col">
        <PasswordCard user={user} />
        <SignInLinkCard user={user} />
      </div>
      <div className="user-cards-col">
        <PasskeysCard user={user} />
        <Card title="Linked accounts"><UserSignInLinks user={user} /></Card>
      </div>
    </div>
  )
}
