import { useState } from 'react'
import { ConfirmDialog, SkeletonBar, describeError } from '@kow/shared'
import { useUnlinkUser, useUserSignInLinks, type SignInLink } from '../api/queries/signInProviders'
import type { User } from '../api/queries/users'
import { CardEmpty } from './insights/InsightsParts'
import { removalText } from './signInProvidersModel'
import { dateText } from '../dates'


/** The name of the outside account: what the provider gave at linking, for display only. */
export const accountName = (link: SignInLink) => link.username || link.email || 'An account'

/** The body of the Linked accounts card: the outside accounts linked to one person, with an admin Unlink. */
export function UserSignInLinks({ user }: { user: User }) {
  const linksQ = useUserSignInLinks(user.id)
  const unlink = useUnlinkUser(user.id)
  const [asking, setAsking] = useState<SignInLink | null>(null)
  const [error, setError] = useState<string | null>(null)
  const links = linksQ.data ?? []

  const run = (link: SignInLink) => {
    setError(null)
    unlink.mutate(link.id, {
      onSuccess: () => setAsking(null),
      onError: (e) => { setAsking(null); setError(removalText(e)) },
    })
  }

  return (
    <div className="mform-body">
        {linksQ.isPending && <div aria-label="Loading linked accounts"><SkeletonBar width={200} /></div>}
        {linksQ.isSuccess && links.length === 0 && <CardEmpty>No outside accounts are linked.</CardEmpty>}
        {linksQ.isError && <p className="mform-error" role="alert">{describeError(linksQ.error, '').message}</p>}
        {links.length > 0 && <ul className="user-links">
          {links.map((link) => (
            <li key={link.id} className="user-link">
              <div>
                <strong>{link.provider_label || 'A deleted provider'}</strong>
                <span className="drawer-note">{accountName(link)}{link.email && link.username ? ` · ${link.email}` : ''}</span>
                <span className="drawer-note">Linked {dateText(link.created_at)} · {link.last_used_at ? `Last used ${dateText(link.last_used_at)}` : 'Never used'}</span>
              </div>
              <button type="button" className="btn" aria-label={`Unlink ${link.provider_label} account ${accountName(link)}`} onClick={() => setAsking(link)}>Unlink</button>
            </li>
          ))}
        </ul>}
        {error && <p className="mform-error" role="alert">{error}</p>}
      {asking && (
        <ConfirmDialog
          tone="danger"
          title={`Unlink the ${asking.provider_label || 'outside'} account?`}
          confirmLabel="Unlink"
          pendingLabel="Unlinking…"
          pending={unlink.isPending}
          onConfirm={() => run(asking)}
          onCancel={() => setAsking(null)}
        >
          <p>{user.display_name} can no longer sign in with {accountName(asking)}, and the sessions that signed in with it end. If it was their only way to sign in, give them a sign-in link.</p>
        </ConfirmDialog>
      )}
    </div>
  )
}
