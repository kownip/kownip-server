import { useId, useState, type FormEvent } from 'react'
import { ErrorPanel, Drawer, DrawerCancel, SkeletonBar, usePhoneLayout } from '@kow/shared'
import { useLibraries } from '../api/queries/libraries'
import { PASSWORD_MIN, USERNAME_RULE, useCreateUser, type User } from '../api/queries/users'
import { Field, FormGroup, FormNotice, FormSections, ToggleList, ToggleRow, type FormSection } from '../components/ModalForm'
import { PASSWORD_HINT, USERNAME_HINT, refusalFor, type FieldName, type Refusal } from './usersModel'
import '../components/ListPage.css'

interface AddUserModalProps {
  onClose: () => void
  onAdded: (user: User) => void
}

/** Add a user in a modal dialog with a side rail separating Account and Library access. An account that exists is
    edited on its own page. */
export function AddUserModal({ onClose, onAdded }: AddUserModalProps) {
  const phone = usePhoneLayout()
  const create = useCreateUser()
  const librariesQ = useLibraries()
  const formId = useId()
  const accountId = `${formId}-account`
  const librariesId = `${formId}-libraries`

  const [section, setSection] = useState(accountId)
  const [username, setUsername] = useState('')
  const [displayName, setDisplayName] = useState('')
  const [password, setPassword] = useState('')
  const [isAdmin, setIsAdmin] = useState(false)
  const [libraryIds, setLibraryIds] = useState<string[]>([])
  const [refusal, setRefusal] = useState<Refusal>()

  const libraries = librariesQ.data?.items ?? []

  const showRefusal = (next: Refusal) => {
    setRefusal(next)
    if (next.field) setSection(accountId)
  }
  const fail = (error: unknown) => showRefusal(refusalFor(error))
  const edit = () => setRefusal(undefined)

  const toggleLibrary = (id: string, on: boolean) => {
    setLibraryIds((current) => (on ? (current.includes(id) ? current : [...current, id]) : current.filter((x) => x !== id)))
    edit()
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const name = displayName.trim()
    if (!USERNAME_RULE.test(username)) return showRefusal({ field: 'username', text: USERNAME_HINT })
    if (!name) return showRefusal({ field: 'display_name', text: 'Type a display name.' })
    if (password.length < PASSWORD_MIN) return showRefusal({ field: 'password', text: PASSWORD_HINT })
    setRefusal(undefined)
    create.mutate(
      {
        username,
        display_name: name,
        password,
        is_admin: isAdmin,
        library_ids: isAdmin ? [] : libraryIds,
      },
      { onSuccess: onAdded, onError: fail },
    )
  }

  const fieldError = (field: FieldName) => (refusal?.field === field ? refusal.text : undefined)
  const formError = refusal && !refusal.field ? refusal.text : undefined

  const sections: FormSection[] = [
    {
      id: accountId,
      title: 'Account',
      invalid: !!refusal?.field,
      content: (
        <>
          <FormGroup title="Account">
            <Field label="Username" hint={USERNAME_HINT} error={fieldError('username')}>
              <input
                value={username}
                onChange={(e) => { setUsername(e.target.value.toLowerCase()); edit() }}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                data-autofocus=""
              />
            </Field>
            <Field label="Display name" error={fieldError('display_name')}>
              <input
                value={displayName}
                onChange={(e) => { setDisplayName(e.target.value); edit() }}
                maxLength={100}
                autoComplete="off"
              />
            </Field>
            <Field wide label="Password" hint={PASSWORD_HINT} error={fieldError('password')}>
              <input
                type="password"
                value={password}
                onChange={(e) => { setPassword(e.target.value); edit() }}
                autoComplete="new-password"
              />
            </Field>
          </FormGroup>

          <FormGroup title="Permissions" columns={1}>
            <ToggleList>
              <ToggleRow
                label="Admin"
                hint="Admins view all libraries and manage users."
                checked={isAdmin}
                onChange={(on) => { setIsAdmin(on); edit() }}
              />
            </ToggleList>
          </FormGroup>
        </>
      ),
    },
    {
      id: librariesId,
      title: 'Library access',
      content: (
        <FormGroup title="Library access" columns={1} lead="Choose which libraries this user can view.">
          {isAdmin ? (
            <FormNotice tone="positive">
              Admins view all libraries. Turn off Admin in Account to choose specific libraries.
            </FormNotice>
          ) : librariesQ.isPending ? (
            <div className="mform-toggles user-lib-skeleton" aria-label="Loading libraries">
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
                <span className="user-lib-count">
                  {libraryIds.length} of {libraries.length} allowed
                </span>
                <div className="user-lib-actions">
                  <button
                    type="button"
                    className="btn"
                    disabled={libraryIds.length === libraries.length}
                    onClick={() => { setLibraryIds(libraries.map((l) => l.id)); edit() }}
                  >
                    Allow all
                  </button>
                  <button
                    type="button"
                    className="btn"
                    disabled={libraryIds.length === 0}
                    onClick={() => { setLibraryIds([]); edit() }}
                  >
                    Clear
                  </button>
                </div>
              </div>
              {libraryIds.length === 0 && (
                <FormNotice tone="warning">
                  No libraries selected. This user sees nothing until you allow a library.
                </FormNotice>
              )}
              <ToggleList>
                {libraries.map((lib) => (
                  <ToggleRow
                    key={lib.id}
                    label={lib.name}
                    hint={lib.kind === 'shows' ? 'Series' : 'Movies'}
                    checked={libraryIds.includes(lib.id)}
                    onChange={(on) => toggleLibrary(lib.id, on)}
                  />
                ))}
              </ToggleList>
            </>
          )}
        </FormGroup>
      ),
    },
  ]

  const footer = (
    <>
      {formError && <FormNotice tone="negative">{formError}</FormNotice>}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={create.isPending}>
        {create.isPending ? 'Saving…' : 'Add user'}
      </button>
    </>
  )

  return (
    <Drawer title="Add user" variant={phone ? 'bottom' : 'modal'} className="user-modal" onClose={onClose} footer={footer}>
      <form id={formId} className="mform" onSubmit={submit} aria-label="Add user">
        <FormSections label="User settings" sections={sections} value={section} onChange={setSection} />
      </form>
    </Drawer>
  )
}
