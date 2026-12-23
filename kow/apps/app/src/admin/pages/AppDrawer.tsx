import { useId, useState, type FormEvent } from 'react'
import { ConfirmDialog, Drawer, Select, Switch, TextInput, DrawerCancel, useChanged } from '@kow/shared'
import { useDeleteClient, useSaveClient, type OIDCClient } from '../api/queries/oidc'
import {
  ACCESS_MAX, ACCESS_MIN, REFRESH_MAX, REFRESH_MIN, TTL_UNITS, draftOf, inputOf, refusalFor, ttlText,
  type Draft, type FieldName, type Refusal, type Ttl,
} from './appsModel'
import { AppSecrets } from './AppSecrets'
import { AppClaims } from './AppClaims'
import { AppSetup } from './AppSetup'
import { FormNotice } from '../components/ModalForm'
import '../components/ListPage.css'

interface AppDrawerProps {
  /** The app being edited; omit to add one. */
  client?: OIDCClient
  onClose: () => void
  /** `secret` is the first secret of a new confidential app, to show once. */
  onSaved: (client: OIDCClient, secret: string | null, created: boolean) => void
  onDeleted: (client: OIDCClient) => void
}

function TtlField({ id, label, value, describedBy, invalid, onChange }: {
  id: string; label: string; value: Ttl; describedBy?: string; invalid: boolean; onChange: (next: Ttl) => void
}) {
  return (
    <span className="ttl-field">
      <TextInput
        id={id}
        inputMode="numeric"
        autoComplete="off"
        aria-label={label}
        aria-describedby={describedBy}
        aria-invalid={invalid ? true : undefined}
        value={value.amount}
        onChange={(e) => onChange({ ...value, amount: e.target.value })}
      />
      <Select
        name={`${label} unit`}
        field
        value={value.unit}
        items={TTL_UNITS.map((unit) => ({ label: unit, checked: unit === value.unit, onSelect: () => onChange({ ...value, unit }) }))}
      />
    </span>
  )
}

/** Add or edit an app. A refusal of one field shows under that field; the rest show above the buttons. */
export function AppDrawer({ client, onClose, onSaved, onDeleted }: AppDrawerProps) {
  const save = useSaveClient()
  const del = useDeleteClient()
  const ids = {
    name: useId(), redirect_uris: useId(), post_logout_redirect_uris: useId(),
    access_token_ttl_s: useId(), refresh_token_ttl_s: useId(),
  }
  const [draft, setDraft] = useState<Draft>(() => draftOf(client))
  const [refusal, setRefusal] = useState<Refusal>()
  const [deleting, setDeleting] = useState(false)
  const set = (patch: Partial<Draft>) => { setDraft((d) => ({ ...d, ...patch })); setRefusal(undefined) }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const made = inputOf(draft)
    if ('refusal' in made) return setRefusal(made.refusal)
    setRefusal(undefined)
    save.mutate(
      { id: client?.id, input: made.input },
      { onSuccess: (res) => onSaved(res.client, res.secret, !client), onError: (e) => setRefusal(refusalFor(e)) },
    )
  }

  const remove = () => {
    if (!client) return
    del.mutate(client.id, {
      onSuccess: () => onDeleted(client),
      onError: (e) => { setDeleting(false); setRefusal(refusalFor(e)) },
    })
  }

  const fieldError = (field: FieldName) => (refusal?.field === field ? refusal.text : undefined)
  const describe = (field: FieldName, hint?: string) =>
    [hint, fieldError(field) ? `${ids[field]}-error` : undefined].filter(Boolean).join(' ') || undefined
  const errorFor = (field: FieldName) =>
    fieldError(field) && <p className="form-error" id={`${ids[field]}-error`} role="alert">{fieldError(field)}</p>
  const formError = refusal && !refusal.field ? refusal.text : undefined
  const formId = useId()
  const changed = useChanged(draft)
  const title = client ? `Edit ${client.name}` : 'Add app'

  return (
    <Drawer
      title={title}
      onClose={onClose}
      unsaved={changed && !save.isPending && !del.isPending}
      className="app-drawer"
      footer={
        <>
          {formError && <FormNotice tone="negative">{formError}</FormNotice>}
          <DrawerCancel />
          <button className="btn primary" type="submit" form={formId} disabled={save.isPending}>
            {save.isPending ? 'Saving…' : client ? 'Save' : 'Add app'}
          </button>
        </>
      }
    >
      <form id={formId} className="edit-form" onSubmit={submit} aria-label={title}>
        <div className="field">
          <label htmlFor={ids.name}>Name</label>
          <input
            id={ids.name}
            value={draft.name}
            maxLength={100}
            autoComplete="off"
            onChange={(e) => set({ name: e.target.value })}
            aria-invalid={fieldError('name') ? true : undefined}
            aria-describedby={describe('name')}
            data-autofocus={client ? undefined : ''}
          />
          {errorFor('name')}
        </div>

        <div className="field">
          <label htmlFor={ids.redirect_uris}>Redirect addresses</label>
          <textarea
            id={ids.redirect_uris}
            rows={3}
            spellCheck={false}
            autoCapitalize="none"
            value={draft.redirects}
            onChange={(e) => set({ redirects: e.target.value })}
            aria-invalid={fieldError('redirect_uris') ? true : undefined}
            aria-describedby={describe('redirect_uris', `${ids.redirect_uris}-hint`)}
          />
          <span className="field-hint" id={`${ids.redirect_uris}-hint`}>One address on each line. Each must match the app's address exactly. Use https.</span>
          {errorFor('redirect_uris')}
        </div>

        <div className="field">
          <label htmlFor={ids.post_logout_redirect_uris}>Sign-out redirect addresses</label>
          <textarea
            id={ids.post_logout_redirect_uris}
            rows={2}
            spellCheck={false}
            autoCapitalize="none"
            value={draft.logouts}
            onChange={(e) => set({ logouts: e.target.value })}
            aria-invalid={fieldError('post_logout_redirect_uris') ? true : undefined}
            aria-describedby={describe('post_logout_redirect_uris', `${ids.post_logout_redirect_uris}-hint`)}
          />
          <span className="field-hint" id={`${ids.post_logout_redirect_uris}-hint`}>Optional. One address on each line. Where people go after they sign out.</span>
          {errorFor('post_logout_redirect_uris')}
        </div>

        <fieldset className="app-options">
          <legend>Options</legend>
          <Switch label="Public app" checked={draft.isPublic} onChange={(on) => set({ isPublic: on, ...(on ? { requirePkce: true } : {}) })} />
          <span className="field-hint">An app that can't keep a secret, for example a phone app or a single-page app. It has no secret and always uses PKCE.</span>
          <Switch label="Require PKCE" checked={draft.isPublic ? true : draft.requirePkce} disabled={draft.isPublic} onChange={(on) => set({ requirePkce: on })} />
          <Switch label="Skip the consent screen" checked={draft.skipConsent} onChange={(on) => set({ skipConsent: on })} />
          <Switch label="Allow plain http redirect addresses" checked={draft.allowHttp} onChange={(on) => set({ allowHttp: on })} />
          <span className="field-hint app-warn">Use this only for an app on your home network. Anyone on the network path can read an http address.</span>
        </fieldset>

        <div className="field">
          <label htmlFor={ids.access_token_ttl_s}>Access token lifetime</label>
          <TtlField
            id={ids.access_token_ttl_s}
            label="Access token lifetime"
            value={draft.access}
            invalid={!!fieldError('access_token_ttl_s')}
            describedBy={describe('access_token_ttl_s', `${ids.access_token_ttl_s}-hint`)}
            onChange={(access) => set({ access })}
          />
          <span className="field-hint" id={`${ids.access_token_ttl_s}-hint`}>From {ttlText(ACCESS_MIN)} to {ttlText(ACCESS_MAX)}.</span>
          {errorFor('access_token_ttl_s')}
        </div>

        <div className="field">
          <label htmlFor={ids.refresh_token_ttl_s}>Refresh token lifetime</label>
          <TtlField
            id={ids.refresh_token_ttl_s}
            label="Refresh token lifetime"
            value={draft.refresh}
            invalid={!!fieldError('refresh_token_ttl_s')}
            describedBy={describe('refresh_token_ttl_s', `${ids.refresh_token_ttl_s}-hint`)}
            onChange={(refresh) => set({ refresh })}
          />
          <span className="field-hint" id={`${ids.refresh_token_ttl_s}-hint`}>From {ttlText(REFRESH_MIN)} to {ttlText(REFRESH_MAX)}.</span>
          {errorFor('refresh_token_ttl_s')}
        </div>

      </form>

      {client && !client.is_public && <AppSecrets client={client} />}
      {client && client.is_public && (
        <section className="drawer-section" aria-label="Secrets">
          <h3>Secrets</h3>
          <p className="drawer-note">A public app has no secret.</p>
        </section>
      )}
      {client && <AppClaims client={client} />}
      {client && <AppSetup client={client} />}

      {client && (
        <section className="drawer-section" aria-label="Delete">
          <h3>Delete</h3>
          <p className="drawer-note">Signs everyone out of this app and removes its secrets.</p>
          <button className="btn" type="button" onClick={() => setDeleting(true)}>Delete {client.name}</button>
        </section>
      )}

      {client && deleting && (
        <ConfirmDialog
          tone="danger"
          title={`Delete ${client.name}?`}
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={del.isPending}
          onConfirm={remove}
          onCancel={() => setDeleting(false)}
        >
          <p>This signs everyone out of {client.name} and removes its secrets. The app can no longer sign people in.</p>
        </ConfirmDialog>
      )}
    </Drawer>
  )
}
