import { useState } from 'react'
import { ConfirmDialog, useAcquisition } from '@kow/shared'
import { useMe, type User } from '../../api/queries/users'
import { ToggleList, ToggleRow } from '../../components/ModalForm'
import { isEmpty, permissionsPatch, permissionsView, type PermissionsDraft } from './AccessModel'
import { AccessCard, useAccessSave } from './AccessCard'

export function AccessPermissionsCard({ user }: { user: User }) {
  const [draft, setDraft] = useState<PermissionsDraft>({})
  const [asking, setAsking] = useState(false)
  const { save, pending, refusal, clear } = useAccessSave(user)
  const me = useMe()
  const acquisition = useAcquisition()
  const view = permissionsView(user, draft)
  const patch = permissionsPatch(user, draft)
  const edit = (next: PermissionsDraft) => { setDraft({ ...draft, ...next }); clear() }
  const onSave = () => {
    if (patch.is_admin === false && user.id === me.id) setAsking(true)
    else save(patch, () => setDraft({}))
  }

  return (
    <AccessCard
      title="Permissions"
      dirty={!isEmpty(patch)}
      pending={pending}
      error={refusal?.text}
      onSave={onSave}
      onDiscard={() => { setDraft({}); clear() }}
    >
      <ToggleList>
        <ToggleRow label="Admin" hint="Admins see all libraries and manage users." checked={view.admin} onChange={(on) => edit({ is_admin: on })} />
        {acquisition && (
          <ToggleRow
            label="Choose Request Options"
            hint="Lets this user pick the profile, client, tags, folder and other advanced fields when they request a title."
            checked={view.advanced}
            disabled={view.admin}
            onChange={(on) => edit({ request_advanced: on })}
          />
        )}
      </ToggleList>
      {asking && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title="Remove your own admin access?"
          confirmLabel="Remove Admin"
          pendingLabel="Removing…"
          pending={pending}
          onConfirm={() => save(patch, () => { setDraft({}); setAsking(false) }, () => setAsking(false))}
          onCancel={() => setAsking(false)}
        >
          <p>You stop seeing this page and cannot manage users until another admin restores access.</p>
        </ConfirmDialog>
      )}
    </AccessCard>
  )
}
