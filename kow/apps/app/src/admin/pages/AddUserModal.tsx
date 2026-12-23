import { useId, useState, type FormEvent } from 'react'
import { ErrorPanel, Drawer, DrawerCancel, SkeletonBar, usePhoneLayout, useChanged } from '@kow/shared'
import { useLibraries } from '../api/queries/libraries'
import { useCreateUser, type User } from '../api/queries/users'
import { Field, FormGroup, FormNotice, FormSections, ToggleList, ToggleRow, type FormSection } from '../components/ModalForm'
import { PASSWORD_HINT, USERNAME_HINT, newPasswordProblem, refusalFor, usernameProblem, type FieldName } from './usersModel'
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
  const [problems, setProblems] = useState<Partial<Record<FieldName | 'form', string>>>({})

  const libraries = librariesQ.data?.items ?? []
  const changed = useChanged([username, displayName, password, isAdmin, libraryIds])

  const fail = (error: unknown) => {
    const { field, text } = refusalFor(error)
    setProblems({ [field ?? 'form']: text })
    if (field) setSection(accountId)
  }
  /** A changed value takes away its own message and the refusal of the whole form; the other fields keep theirs. */
  const edit = (field?: FieldName) => setProblems((now) => ({ ...now, form: undefined, ...(field && { [field]: undefined }) }))

  const toggleLibrary = (id: string, on: boolean) => {
    setLibraryIds((current) => (on ? (current.includes(id) ? current : [...current, id]) : current.filter((x) => x !== id)))
    edit()
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const name = displayName.trim()
    // Every field is checked, so one press names all that is wrong.
    const found = {
      username: usernameProblem(username),
      display_name: name ? undefined : 'Type a display name.',
      password: newPasswordProblem(password),
    }
    setProblems(found)
    if (found.username || found.display_name || found.password) return setSection(accountId)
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


  const sections: FormSection[] = [
    {
      id: accountId,
      title: 'Account',
      invalid: !!(problems.username || problems.display_name || problems.password),
      content: (
        <>
          <FormGroup title="Account">
            <Field label="Username" hint={USERNAME_HINT} error={problems.username}>
              <input
                value={username}
                onChange={(e) => { setUsername(e.target.value.toLowerCase()); edit('username') }}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                data-autofocus=""
              />
            </Field>
            <Field label="Display name" error={problems.display_name}>
              <input
                value={displayName}
                onChange={(e) => { setDisplayName(e.target.value); edit('display_name') }}
                maxLength={100}
                autoComplete="off"
              />
            </Field>
            <Field wide label="Password" hint={PASSWORD_HINT} error={problems.password}>
              <input
                type="password"
                value={password}
                onChange={(e) => { setPassword(e.target.value); edit('password') }}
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
      {problems.form && <FormNotice tone="negative">{problems.form}</FormNotice>}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={create.isPending}>
        {create.isPending ? 'Saving…' : 'Add user'}
      </button>
    </>
  )

  return (
    <Drawer title="Add user" variant={phone ? 'bottom' : 'modal'} className="user-modal" onClose={onClose} unsaved={changed && !create.isPending} footer={footer}>
      <form id={formId} className="mform" onSubmit={submit} aria-label="Add user">
        <FormSections label="User settings" sections={sections} value={section} onChange={setSection} />
      </form>
    </Drawer>
  )
}
