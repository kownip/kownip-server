import { useMemo, useState } from 'react'
import { useLibraries } from '../api/queries/libraries'
import { useNavigate } from '../router'
import { useMe, useUpdateUser, useUsers, type UserPatch } from '../api/queries/users'
import {
  ConfirmDialog,
  Menu,
  type MenuEntry,
  useNow,
  useToast,
  AddIcon,
  FilterIcon,
  GearIcon, ErrorPanel, EmptyState
} from '@kow/shared'
import { localStorageTablePrefs, useTablePrefs } from '../components/tablePrefs'
import { ADMIN_TABLES } from '../storageKeys'
import { Tip, Toolbar, ToolDivider, ToolGroup } from '../components/Toolbar'
import { AddUserModal } from './AddUserModal'
import { SignInApprovals } from './SignInApprovals'
import { USER_COLUMNS, UsersTable } from './UsersTable'
import { ResetPasswordDialog } from './user/ResetPasswordDialog'
import { userPath } from './user/userTabs'
import {
  FILTER_LABEL,
  FILTER_ORDER,
  accessOf,
  leadLine,
  matchesFilter,
  refusalFor,
  type FilterId,
  type UserRow,
} from './usersModel'
import './pages.css'
import './Users.css'

/** One prefs key per table; the page owns the instance so the gear menu and the table agree. */
const TABLE_STORE = localStorageTablePrefs(ADMIN_TABLES.users)
const DEFAULT_HIDDEN = USER_COLUMNS.filter((column) => column.defaultHidden).map((column) => column.id)

/** The one dialog the list can have open: a new person, or a new password for one person. */
type Open = { kind: 'add' } | { kind: 'password'; id: string } | null

/** The two changes that ask first: switching someone off, and taking admin from yourself. */
type Ask = { kind: 'disable' | 'demote'; id: string } | null

export function Users() {
  const toast = useToast()
  const navigate = useNavigate()
  const now = useNow()
  const me = useMe()
  const usersQ = useUsers()
  const librariesQ = useLibraries()
  const update = useUpdateUser()
  const tablePrefs = useTablePrefs(TABLE_STORE, DEFAULT_HIDDEN)
  const [filter, setFilter] = useState<FilterId>('all')
  const [open, setOpen] = useState<Open>(null)
  const [ask, setAsk] = useState<Ask>(null)

  const users = useMemo(() => usersQ.data ?? [], [usersQ.data])
  const libraries = useMemo(() => librariesQ.data?.items ?? [], [librariesQ.data])
  const rows: UserRow[] = users.map((user) => ({ user, access: accessOf(user, libraries) }))
  const shown = rows.filter((r) => matchesFilter(r, filter))

  const loading = usersQ.isPending
  const failed = usersQ.isError && !usersQ.data
  const retry = () => { void usersQ.refetch() }

  const userOf = (id: string) => users.find((u) => u.id === id)
  const resetting = open?.kind === 'password' ? userOf(open.id) : undefined

  const change = (id: string, patch: UserPatch, done: string, after?: () => void) =>
    update.mutate({ id, patch }, {
      onSuccess: () => { toast(done); after?.() },
      onError: (error) => { after?.(); toast(refusalFor(error).text) },
    })

  const setAdmin = (id: string, admin: boolean) => {
    const user = userOf(id)
    if (!user) return
    if (!admin && id === me.id) return setAsk({ kind: 'demote', id })
    change(id, { is_admin: admin }, admin ? `${user.display_name} is an admin.` : `${user.display_name} is no longer an admin.`)
  }

  const enable = (id: string) => {
    const user = userOf(id)
    if (user) change(id, { disabled: false }, `Enabled ${user.display_name}.`)
  }

  const confirmAsk = () => {
    const user = ask ? userOf(ask.id) : undefined
    if (!ask || !user) return setAsk(null)
    if (ask.kind === 'disable') change(ask.id, { disabled: true }, `Disabled ${user.display_name}.`, () => setAsk(null))
    else change(ask.id, { is_admin: false }, 'You are no longer an admin.', () => setAsk(null))
  }

  const filterCount = (id: FilterId) => rows.filter((r) => matchesFilter(r, id)).length
  const filterItems: MenuEntry[] = FILTER_ORDER.map((id) => ({
    label: `${FILTER_LABEL[id]} (${filterCount(id)})`,
    onSelect: () => setFilter(id),
    checked: filter === id,
  }))
  const filterLabel = filter === 'all' ? 'Filter Users' : `Filter: ${FILTER_LABEL[filter]}`
  const lead = loading || failed ? '' : filter === 'all' ? leadLine(shown) : `${shown.length} of ${rows.length} · ${FILTER_LABEL[filter]}`

  const columnChoices = USER_COLUMNS.filter((column) => column.hideable !== false)
  const hiddenColumns = columnChoices.filter((column) => tablePrefs.isHidden(column.id)).length
  const columnItems: MenuEntry[] = [
    { group: 'Columns' },
    ...columnChoices.map((column) => ({
      label: column.header,
      checked: !tablePrefs.isHidden(column.id),
      onSelect: () => tablePrefs.toggle(column.id),
    })),
    'separator',
    { label: 'Show All Columns', onSelect: tablePrefs.showAll },
  ]
  const customised = columnChoices.some((column) => tablePrefs.isHidden(column.id) !== DEFAULT_HIDDEN.includes(column.id))
  const settingsLabel = !customised
    ? 'Table Settings'
    : `Table Settings: ${hiddenColumns} of ${columnChoices.length} columns hidden`

  const asked = ask ? userOf(ask.id) : undefined
  const table = (items: UserRow[], skeleton = false) => (
    <UsersTable
      rows={items}
      now={now}
      meId={me.id}
      prefs={tablePrefs}
      loading={skeleton}
      onOpen={(id) => navigate(userPath(id))}
      onResetPassword={(id) => setOpen({ kind: 'password', id })}
      onDisable={(id) => setAsk({ kind: 'disable', id })}
      onEnable={enable}
      onSetAdmin={setAdmin}
    />
  )

  return (
    <div className="list-page page-head users-page">
      <div className="kow-page-title">
        <h1>Users</h1>
      </div>

      <Toolbar label="User Actions" lead={<span className="count">{lead}</span>}>
        <ToolGroup>
          <button type="button" className="icon-btn add-btn" aria-label="Add User" onClick={() => setOpen({ kind: 'add' })}>
            <AddIcon />
            <Tip>Add User</Tip>
          </button>
        </ToolGroup>
        <ToolDivider />
        <ToolGroup>
          <Menu
            label="Filter Users"
            triggerClassName={`icon-btn filter-btn${filter === 'all' ? '' : ' on'}`}
            triggerLabel={filterLabel}
            triggerTip={filterLabel}
            selection="single"
            items={filterItems}
          >
            <FilterIcon />
          </Menu>
          <Menu
            label="Table Settings"
            triggerClassName={`icon-btn table-settings-btn${customised ? ' on' : ''}`}
            triggerLabel={settingsLabel}
            triggerTip={settingsLabel}
            triggerTipEnd
            selection="multiple"
            items={columnItems}
            closeOnSelect={false}
          >
            <GearIcon />
          </Menu>
        </ToolGroup>
      </Toolbar>

      <SignInApprovals />

      {loading ? (
        table([], true)
      ) : failed ? (
        <section aria-label="Users">
          <ErrorPanel error={usersQ.error} title="Couldn't load the users" onRetry={retry} />
        </section>
      ) : rows.length === 0 ? (
        <section aria-label="Users">
          <EmptyState className="empty" action={<button className="btn" type="button" onClick={() => setOpen({ kind: 'add' })}>Add a User</button>}>No users yet. Add one so someone besides you can sign in.</EmptyState>
        </section>
      ) : shown.length === 0 ? (
        <EmptyState className="live-none" role="status">No user matches this view.</EmptyState>
      ) : (
        table(shown)
      )}

      {open?.kind === 'add' && (
        <AddUserModal
          onClose={() => setOpen(null)}
          onAdded={(made) => { setOpen(null); toast(`Added ${made.display_name}.`); navigate(userPath(made.id)) }}
        />
      )}

      {resetting && (
        <ResetPasswordDialog
          user={resetting}
          onClose={() => setOpen(null)}
          onSaved={(message) => { setOpen(null); toast(message) }}
        />
      )}

      {ask && asked && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={ask.kind === 'disable' ? `Disable ${asked.display_name}?` : 'Remove your own admin access?'}
          confirmLabel={ask.kind === 'disable' ? 'Disable' : 'Remove Admin'}
          pendingLabel={ask.kind === 'disable' ? 'Disabling…' : 'Removing…'}
          pending={update.isPending}
          onConfirm={confirmAsk}
          onCancel={() => setAsk(null)}
        >
          <p>
            {ask.kind === 'demote'
              ? 'You stop seeing this page and cannot manage users until another admin restores access.'
              : asked.id === me.id
                ? "This is you. You're signed out here and can't sign in again until another admin enables you."
                : `${asked.display_name} is signed out everywhere and can't sign in until you enable them.`}
          </p>
        </ConfirmDialog>
      )}
    </div>
  )
}
