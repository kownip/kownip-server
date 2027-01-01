import { useState } from 'react'
import { ErrorPanel, SkeletonBar } from '@kow/shared'
import { useLibraries } from '../../api/queries/libraries'
import type { User } from '../../api/queries/users'
import { FormNotice, ToggleList, ToggleRow } from '../../components/ModalForm'
import '../Users.css'
import { isEmpty, librariesPatch, type LibrariesDraft } from './AccessModel'
import { AccessCard, useAccessSave } from './AccessCard'

export function AccessLibrariesCard({ user }: { user: User }) {
  const librariesQ = useLibraries()
  const [draft, setDraft] = useState<LibrariesDraft>({})
  const { save, pending, refusal, clear } = useAccessSave(user)
  const libraries = librariesQ.data?.items ?? []
  const ids = draft.library_ids ?? user.library_ids
  const patch = librariesPatch(user, draft)
  const choose = (next: string[]) => { setDraft({ library_ids: next }); clear() }
  const toggle = (id: string, on: boolean) => choose(on ? (ids.includes(id) ? ids : [...ids, id]) : ids.filter((x) => x !== id))

  return (
    <AccessCard
      title="Libraries"
      about="Choose which libraries this user can view."
      dirty={!isEmpty(patch)}
      pending={pending}
      error={refusal?.text}
      onSave={() => save(patch, () => setDraft({}))}
      onDiscard={() => { setDraft({}); clear() }}
    >
      {user.is_admin ? (
        <FormNotice tone="positive">Admins see all libraries. Turn off Admin to choose specific libraries.</FormNotice>
      ) : librariesQ.isPending ? (
        <div className="mform-toggles user-lib-skeleton" aria-label="Loading Libraries">
          <div className="user-lib-skeleton-row"><SkeletonBar width={160} /></div>
          <div className="user-lib-skeleton-row"><SkeletonBar width={120} /></div>
          <div className="user-lib-skeleton-row"><SkeletonBar width={140} /></div>
        </div>
      ) : librariesQ.isError && !librariesQ.data ? (
        <ErrorPanel error={librariesQ.error} title="Could not load libraries" onRetry={() => void librariesQ.refetch()} />
      ) : libraries.length === 0 ? (
        <FormNotice tone="warning">No libraries exist yet. Add one on the Libraries page.</FormNotice>
      ) : (
        <>
          <div className="user-lib-bar">
            <span className="user-lib-count">{ids.length} of {libraries.length} allowed</span>
            <div className="user-lib-actions">
              <button type="button" className="btn" disabled={ids.length === libraries.length} onClick={() => choose(libraries.map((l) => l.id))}>Allow All</button>
              <button type="button" className="btn" disabled={ids.length === 0} onClick={() => choose([])}>Clear</button>
            </div>
          </div>
          {ids.length === 0 && <FormNotice tone="warning">No libraries selected. This user sees nothing until you allow a library.</FormNotice>}
          <ToggleList>
            {libraries.map((lib) => (
              <ToggleRow key={lib.id} label={lib.name} hint={lib.kind === 'shows' ? 'Series' : 'Movies'} checked={ids.includes(lib.id)} onChange={(on) => toggle(lib.id, on)} />
            ))}
          </ToggleList>
        </>
      )}
    </AccessCard>
  )
}
