import { useState } from 'react'
import { ConfirmDialog, Panel, useErrorToast, useToast } from '@kow/shared'
import { useApproveSignIn, useRefuseSignIn, useSignInApprovals, type SignInApproval } from '../api/queries/signInProviders'
import { momentText } from '../dates'


/** The accounts that an outside sign-in made and that wait for approval, oldest first. Absent when there are none.
    Approve turns the account on. Refuse deletes it, after a confirm: it was never used. */
export function SignInApprovals() {
  const toast = useToast()
  const showError = useErrorToast()
  const approvalsQ = useSignInApprovals()
  const approve = useApproveSignIn()
  const refuse = useRefuseSignIn()
  const [asking, setAsking] = useState<SignInApproval | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const items = approvalsQ.data ?? []
  if (items.length === 0) return null

  const runApprove = (item: SignInApproval) => {
    setBusy(item.user_id)
    approve.mutate(item.user_id, {
      onSuccess: () => toast(`Approved ${item.display_name}. They can sign in with ${item.provider_label} now.`),
      onError: (e) => showError(e, `Couldn't approve ${item.display_name}`),
      onSettled: () => setBusy(null),
    })
  }

  const runRefuse = (item: SignInApproval) => {
    refuse.mutate(item.user_id, {
      onSuccess: () => { setAsking(null); toast(`Refused ${item.display_name}. The account is deleted.`) },
      onError: (e) => { setAsking(null); showError(e, `Couldn't refuse ${item.display_name}`) },
    })
  }

  return (
    <Panel title="Accounts waiting for approval" className="approvals">
      <p className="approvals-lead">These people signed in with an outside account for the first time. They cannot sign in until you approve them.</p>
      <ul className="approvals-list">
        {items.map((item) => (
          <li key={item.user_id} className="approval">
            <div className="approval-who">
              <strong>{item.display_name}</strong>
              <span className="approval-sub">@{item.username}</span>
              {item.email && <span className="approval-sub">{item.email}</span>}
              <span className="approval-sub">{item.provider_label} · {momentText(item.requested_at)}</span>
            </div>
            <div className="approval-actions">
              <button type="button" className="btn" aria-label={`Refuse ${item.display_name}`} disabled={busy === item.user_id} onClick={() => setAsking(item)}>Refuse</button>
              <button type="button" className="btn primary" aria-label={`Approve ${item.display_name}`} disabled={busy === item.user_id} onClick={() => runApprove(item)}>
                {busy === item.user_id ? 'Approving…' : 'Approve'}
              </button>
            </div>
          </li>
        ))}
      </ul>
      {asking && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={`Refuse ${asking.display_name}?`}
          confirmLabel="Refuse"
          pendingLabel="Refusing…"
          pending={refuse.isPending}
          onConfirm={() => runRefuse(asking)}
          onCancel={() => setAsking(null)}
        >
          <p>kownip deletes this account. It was never used. If {asking.display_name} signs in with {asking.provider_label} again, a new request shows here.</p>
        </ConfirmDialog>
      )}
    </Panel>
  )
}
