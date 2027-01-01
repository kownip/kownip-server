import { useState } from 'react'
import { Field, ToggleList, ToggleRow } from '../../components/ModalForm'
import type { User } from '../../api/queries/users'
import { cardRefusal, fieldRefusal, isEmpty, profilePatch, profileView, type ProfileDraft } from './AccessModel'
import { AccessCard, useAccessSave } from './AccessCard'

export function AccessProfileCard({ user }: { user: User }) {
  const [draft, setDraft] = useState<ProfileDraft>({})
  const { save, pending, refusal, setRefusal, clear } = useAccessSave(user)
  const view = profileView(user, draft)
  const patch = profilePatch(user, draft)
  const edit = (next: ProfileDraft) => { setDraft({ ...draft, ...next }); clear() }

  const onSave = () => {
    if (!view.display_name.trim()) return setRefusal({ field: 'display_name', text: 'Type a display name.' })
    save(patch, () => setDraft({}))
  }

  return (
    <AccessCard
      title="Profile"
      dirty={!isEmpty(patch)}
      pending={pending}
      error={cardRefusal(refusal, ['display_name', 'email'])}
      onSave={onSave}
      onDiscard={() => { setDraft({}); clear() }}
    >
      <div className="mform-grid">
        <Field label="Username" hint="The username cannot change.">
          <input value={user.username} readOnly autoComplete="off" spellCheck={false} />
        </Field>
        <Field label="Display Name" error={fieldRefusal(refusal, 'display_name')}>
          <input value={view.display_name} maxLength={100} autoComplete="off" onChange={(e) => edit({ display_name: e.target.value })} />
        </Field>
        <Field wide label="Email" hint="Leave empty for no email." error={fieldRefusal(refusal, 'email')}>
          <input type="email" value={view.email} autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={(e) => edit({ email: e.target.value })} />
        </Field>
        <ToggleList>
          <ToggleRow
            label="Email Verified"
            hint={view.has ? 'A changed email is unverified unless you turn this on.' : 'Add an email first.'}
            checked={view.verified}
            disabled={!view.has}
            onChange={(on) => edit({ email_verified: on })}
          />
        </ToggleList>
      </div>
    </AccessCard>
  )
}
