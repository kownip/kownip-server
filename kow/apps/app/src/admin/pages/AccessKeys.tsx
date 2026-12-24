/* Access keys: the keys other apps read the library with (the .strm export's URLs, the WebDAV share). A key acts as
   one user. Its secret is shown once, when it is made. A revoked key stays listed, greyed. */
import { useId, useMemo, useState } from 'react'
import {
  ApiError, ConfirmDialog, Drawer, EmptyState, ErrorPanel, Menu, SettingsSection, useNow, usePhoneLayout, useToast, AddIcon, DotsIcon, RefreshIcon,
  describeError, type MenuEntry, DrawerCancel
} from '@kow/shared'
import { useAccessKeys, useCreateAccessKey, useRevokeAccessKey, type AccessKey, type AccessKeyCreated } from '../api/queries/otherApps'
import { useUserList } from '../api/queries/users'
import { CopyButton } from '../components/CopyButton'
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { Field, FormGroup, FormNotice } from '../components/ModalForm'
import { localStorageTablePrefs, useTablePrefs } from '../components/tablePrefs'
import { ADMIN_TABLES } from '../storageKeys'
import { Tip, Toolbar, ToolDivider, ToolGroup } from '../components/Toolbar'
import { ago } from '../../title/acquisition'
import { dateText } from '../dates'
import './pages.css'
import './Apps.css'
import './OtherApps.css'

const TABLE_STORE = localStorageTablePrefs(ADMIN_TABLES.accessKeys)

type KeyColumnId = 'name' | 'user' | 'created' | 'used' | 'revoked' | 'act'

const plural = (n: number, one: string) => `${n} ${n === 1 ? one : `${one}s`}`

/** The dialog that makes a key: a name and the user it acts as. moss's refusal shows under the field it names. */
function CreateKey({ onClose, onCreated }: { onClose: () => void; onCreated: (key: AccessKeyCreated) => void }) {
  const phone = usePhoneLayout()
  const formId = useId()
  const usersQ = useUserList()
  const create = useCreateAccessKey()
  const users = useMemo(
    () => (usersQ.data ?? []).filter((u) => !u.disabled).sort((a, b) => a.username.localeCompare(b.username)),
    [usersQ.data],
  )
  const [name, setName] = useState('')
  const [userId, setUserId] = useState('')
  const [missing, setMissing] = useState<{ name?: string; user?: string }>({})
  const [refusal, setRefusal] = useState<{ field?: 'name' | 'user'; text: string }>()

  const submit = (event: React.FormEvent) => {
    event.preventDefault()
    const need = { name: name.trim() ? undefined : 'Give the key a name.', user: userId ? undefined : 'Choose a user.' }
    setMissing(need)
    setRefusal(undefined)
    if (need.name || need.user) return
    create.mutate({ name: name.trim(), user_id: userId }, {
      onSuccess: onCreated,
      onError: (error) => {
        if (error instanceof ApiError && error.code === 'invalid_name') setRefusal({ field: 'name', text: 'Use a name of 1 to 200 characters.' })
        else if (error instanceof ApiError && error.code === 'invalid_user') setRefusal({ field: 'user', text: 'This user does not exist. Choose another.' })
        else setRefusal({ text: describeError(error, "Couldn't make the key").message })
      },
    })
  }

  const footer = (
    <>
      {refusal && !refusal.field && <FormNotice tone="negative">{refusal.text}</FormNotice>}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={create.isPending}>{create.isPending ? 'Making…' : 'Make key'}</button>
    </>
  )

  return (
    <Drawer
      title="New access key"
      description="The app sees the libraries this user may see."
      onClose={onClose}
      unsaved={(name !== '' || userId !== '') && !create.isPending}
      variant={phone ? 'bottom' : 'modal'}
      className="key-form-modal"
      footer={footer}
    >
      <form id={formId} className="mform" onSubmit={submit} aria-label="New access key" noValidate>
        <FormGroup title="Key">
          <Field label="Name" hint="Say which app uses it, for example Jellyfin." error={missing.name ?? (refusal?.field === 'name' ? refusal.text : undefined)}>
            <input value={name} maxLength={200} autoComplete="off" onChange={(e) => { setName(e.target.value); setMissing((m) => ({ ...m, name: undefined })) }} data-autofocus="" />
          </Field>
          <Field label="User" error={missing.user ?? (refusal?.field === 'user' ? refusal.text : (usersQ.isError ? "Couldn't load the users." : undefined))}>
            <select value={userId} onChange={(e) => { setUserId(e.target.value); setMissing((m) => ({ ...m, user: undefined })) }}>
              <option value="" disabled>{usersQ.isPending ? 'Loading…' : 'Choose a user'}</option>
              {users.map((u) => <option key={u.id} value={u.id}>{u.display_name && u.display_name !== u.username ? `${u.display_name} (${u.username})` : u.username}</option>)}
            </select>
          </Field>
        </FormGroup>
      </form>
    </Drawer>
  )
}

/** A new key's secret, shown once. It lives only in this dialog's state: closing forgets it. */
function KeySecret({ created, onClose }: { created: AccessKeyCreated; onClose: () => void }) {
  return (
    <ConfirmDialog layer="page" title={`Copy the secret of ${created.name}`} confirmLabel="Close" hideConfirm cancelLabel="Close" onConfirm={onClose} onCancel={onClose}>
      <div className="app-secret">
        <p><strong>Copy it now; it won't be shown again.</strong></p>
        <div className="app-secret-row">
          <span className="app-secret-k">Secret</span>
          <code className="mono app-secret-v" aria-label="Secret">{created.secret}</code>
          <CopyButton value={created.secret} label="Copy secret" />
        </div>
      </div>
    </ConfirmDialog>
  )
}

/** The Access keys tab of the Security page: the keys in one section with its toolbar and table. */
export function AccessKeys() {
  const toast = useToast()
  const now = useNow(60_000)
  const keysQ = useAccessKeys()
  const revoke = useRevokeAccessKey()
  const prefs = useTablePrefs(TABLE_STORE, [])
  const [creating, setCreating] = useState(false)
  const [created, setCreated] = useState<AccessKeyCreated | null>(null)
  const [revoking, setRevoking] = useState<string | null>(null)
  const [revokeError, setRevokeError] = useState<string>()

  const keys = useMemo(() => keysQ.data ?? [], [keysQ.data])
  const revokedCount = keys.filter((k) => k.revoked_at).length
  const lead = keysQ.isPending || keysQ.isError ? '' : `${plural(keys.length, 'key')}${revokedCount ? ` · ${revokedCount} revoked` : ''}`
  const target = revoking ? keys.find((k) => k.id === revoking) : undefined

  const columns: DataTableColumn<AccessKey, KeyColumnId>[] = [
    { id: 'name', header: 'Name', hideable: false, label: false, cellClassName: 'name', minWidth: 160, sortValue: (k) => k.name.toLowerCase(), render: (k) => <span className="nm">{k.name}</span> },
    { id: 'user', header: 'User', label: 'Acts as', cellClassName: 'user', defaultWidth: 160, minWidth: 110, sortValue: (k) => k.username.toLowerCase(), render: (k) => k.username },
    { id: 'created', header: 'Created', numeric: true, defaultWidth: 124, minWidth: 108, cellClassName: 'dim created', sortValue: (k) => k.created_at, render: (k) => dateText(k.created_at) },
    { id: 'used', header: 'Last used', numeric: true, defaultWidth: 124, minWidth: 108, cellClassName: 'dim used', sortValue: (k) => k.last_used_at ?? '', render: (k) => (k.last_used_at ? ago(k.last_used_at, now.getTime()) : 'never') },
    {
      id: 'revoked', header: 'Revoked', label: false, cellClassName: 'revoked', defaultWidth: 184, minWidth: 120, sortValue: (k) => k.revoked_at ?? '',
      render: (k) => (k.revoked_at ? <span className="pill">Revoked {dateText(k.revoked_at)}</span> : null),
    },
    {
      id: 'act', header: 'Actions', defaultWidth: 44, hideable: false, resizable: false, headerHidden: true, label: false, cellClassName: 'act', pinned: 'right',
      // A revoked key cannot be revoked again, so it has no menu.
      render: (k) => {
        if (k.revoked_at) return null
        const items: MenuEntry[] = [{ label: 'Revoke', onSelect: () => { setRevokeError(undefined); setRevoking(k.id) } }]
        return (
          <Menu label={`Actions for ${k.name}`} triggerClassName="icon-btn row-menu" triggerLabel={`Actions for ${k.name}`} items={items}>
            <DotsIcon />
          </Menu>
        )
      },
    },
  ]

  const doRevoke = () => {
    if (!target) return setRevoking(null)
    revoke.mutate(target.id, {
      onSuccess: () => { setRevoking(null); toast(`Revoked ${target.name}.`) },
      onError: (error) => setRevokeError(describeError(error, "Couldn't revoke the key").message),
    })
  }

  return (
    <>
      <SettingsSection title="Access keys" about="Make one key for each app. The secret shows once, when you make the key. A revoked key stops working at once.">
        <Toolbar label="Access key actions" lead={<span className="count">{lead}</span>}>
          <ToolGroup>
            <button type="button" className="icon-btn add-btn" aria-label="New access key" onClick={() => setCreating(true)}>
              <AddIcon />
              <Tip>New access key</Tip>
            </button>
          </ToolGroup>
          <ToolDivider />
          <ToolGroup>
            <button type="button" className="icon-btn" aria-label="Refresh access keys" onClick={() => void keysQ.refetch()}>
              <RefreshIcon />
              <Tip end>Refresh access keys</Tip>
            </button>
          </ToolGroup>
        </Toolbar>

        {keysQ.isError ? (
          <section aria-label="Access keys">
            <ErrorPanel error={keysQ.error} title="Couldn't load the access keys" onRetry={() => void keysQ.refetch()} />
          </section>
        ) : !keysQ.isPending && keys.length === 0 ? (
          <section aria-label="Access keys">
            <EmptyState className="empty" action={<button className="btn" type="button" onClick={() => setCreating(true)}>Make a key</button>}>
              No access keys yet. Make one for each app that reads the library.
            </EmptyState>
          </section>
        ) : (
          <DataTable
            className="keys-table dt-flat"
            label="Access keys"
            rows={keys}
            columns={columns}
            rowKey={(k) => k.id}
            initialSort={{ id: 'created', dir: 'desc' }}
            prefs={prefs}
            loading={keysQ.isPending}
            rowClassName={(k) => (k.revoked_at ? 'is-revoked' : undefined)}
          />
        )}
      </SettingsSection>

      {creating && (
        <CreateKey
          onClose={() => setCreating(false)}
          onCreated={(key) => { setCreating(false); setCreated(key) }}
        />
      )}

      {created && <KeySecret created={created} onClose={() => setCreated(null)} />}

      {target && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={`Revoke ${target.name}?`}
          confirmLabel="Revoke"
          pendingLabel="Revoking…"
          pending={revoke.isPending}
          onConfirm={doRevoke}
          onCancel={() => setRevoking(null)}
        >
          <p>Apps that use this key can no longer read the library. Its .strm files and WebDAV sign-in stop working. You cannot undo this.</p>
          {revokeError && <p className="form-error" role="alert">{revokeError}</p>}
        </ConfirmDialog>
      )}
    </>
  )
}
