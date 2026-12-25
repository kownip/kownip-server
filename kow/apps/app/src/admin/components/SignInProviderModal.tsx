import { useId, useState, type FormEvent } from 'react'
import { ChoiceList, ConfirmDialog, Drawer, unreachableText, DrawerCancel } from '@kow/shared'
import { useDeleteProvider, useSaveProvider, useTestProvider, type SignInProvider } from '../api/queries/signInProviders'
import { Link } from '../router'
import {
  DEFAULT_SCOPES, LABEL_MAX, PUBLIC_URL_LINK, UNKNOWN_CHOICES, changed, dependentsOf, draftOf, inputOf, plural, refusalFor, testFailText, testText,
  type Draft, type FieldName, type Refusal,
} from '../pages/signInProvidersModel'
import { CopyButton } from './CopyButton'
import { FactList, FactRow, Field, FormGroup, FormNotice, ToggleList, ToggleRow } from './ModalForm'
import './SignInProviders.css'

interface SignInProviderModalProps {
  /** The provider being edited; omit to add one. */
  provider?: SignInProvider
  /** The provider was added a moment ago: the form says what to do next. */
  added?: boolean
  onClose: () => void
  /** `created` is true for the first save of a new provider. The dialog then stays open on it. */
  onSaved: (provider: SignInProvider, created: boolean) => void
  onDeleted: (message: string) => void
}

/** The result line of Test connection. */
type TestResult = { ok: true; text: string } | { ok: false; text: string }

/** Add or edit an outside sign-in provider. A new provider is saved off first: then the redirect URI exists, to copy
    into the client settings of the provider. Test connection uses the saved settings. */
export function SignInProviderModal({ provider, added = false, onClose, onSaved, onDeleted }: SignInProviderModalProps) {
  const save = useSaveProvider()
  const test = useTestProvider()
  const remove = useDeleteProvider()
  const formId = useId()
  const [draft, setDraft] = useState<Draft>(() => draftOf(provider))
  const [refusal, setRefusal] = useState<Refusal>()
  const [result, setResult] = useState<TestResult>()
  const [deleting, setDeleting] = useState<'ask' | { count: number } | null>(null)
  const dirty = changed(draft, provider)

  const set = (patch: Partial<Draft>) => { setDraft((d) => ({ ...d, ...patch })); setRefusal(undefined); setResult(undefined) }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const made = inputOf(draft, provider)
    if ('refusal' in made) return setRefusal(made.refusal)
    setRefusal(undefined)
    save.mutate(
      { id: provider?.id, input: made.input },
      { onSuccess: (saved) => onSaved(saved, !provider), onError: (e) => setRefusal(refusalFor(e, made.input.label)) },
    )
  }

  const runTest = () => {
    if (!provider) return
    setRefusal(undefined)
    setResult(undefined)
    test.mutate(provider.id, {
      onSuccess: (answer) => setResult({ ok: true, text: `${dirty ? 'With the saved settings: ' : ''}${testText(answer)}` }),
      onError: (e) => setResult({ ok: false, text: testFailText(e) }),
    })
  }

  const runDelete = (removeLinks: boolean) => {
    if (!provider) return
    remove.mutate({ id: provider.id, removeLinks }, {
      onSuccess: () => onDeleted(`Deleted ${provider.label}.`),
      onError: (e) => {
        const count = dependentsOf(e)
        if (count !== undefined && !removeLinks) return setDeleting({ count })
        setDeleting(null)
        setRefusal(refusalFor(e, provider.label))
      },
    })
  }

  const errorOf = (field: FieldName) => (refusal?.field === field ? refusal.text : undefined)
  const title = provider ? `Edit ${provider.label}` : 'Add sign-in provider'
  // Identifiers: no capitals, corrections or spell check added by the keyboard.
  const plain = { autoCapitalize: 'none', autoCorrect: 'off', spellCheck: false } as const
  const lastError = provider?.status.error

  const notice = result
    ? <FormNotice tone={result.ok ? 'positive' : 'negative'}>{result.text}</FormNotice>
    : refusal && !refusal.field
      ? <FormNotice tone="negative">{refusal.text}{refusal.publicUrl && <> <Link to={PUBLIC_URL_LINK}>Open the public URL setting</Link>.</>}</FormNotice>
      : null

  const footer = (
    <>
      {notice}
      {provider && <button className="btn danger drawer-foot-start" type="button" onClick={() => setDeleting('ask')}>Delete</button>}
      {provider && <button className="btn" type="button" onClick={runTest} disabled={test.isPending}>{test.isPending ? 'Testing…' : 'Test connection'}</button>}
      <DrawerCancel>{provider && !dirty ? 'Close' : 'Cancel'}</DrawerCancel>
      <button className="btn primary" type="submit" form={formId} disabled={save.isPending || (!!provider && !dirty)}>{save.isPending ? 'Saving…' : 'Save'}</button>
    </>
  )

  return (
    <Drawer
      title={title}
      description="People sign in to kownip with their account at this provider: Pocket ID, Authelia, Authentik or any OpenID Connect server."
      onClose={onClose}
      unsaved={dirty && !save.isPending && !remove.isPending}
      variant="modal"
      className="signin-provider-modal"
      footer={footer}
    >
      <form id={formId} className="mform" onSubmit={submit} aria-label={title}>
        {added && <FormNotice tone="positive">Added. Copy the redirect URI into the client settings of the provider. Then test the connection and turn the provider on.</FormNotice>}
        {lastError && !result && <FormNotice tone="warning">The last check failed. {unreachableText(lastError)}</FormNotice>}
        <FormGroup title="Provider">
          <Field label="Label" hint={`The button says "Sign in with ${draft.label.trim() || '…'}".`} error={errorOf('label')}>
            <input value={draft.label} maxLength={LABEL_MAX} autoComplete="off" onChange={(e) => set({ label: e.target.value })} data-autofocus={provider ? undefined : ''} />
          </Field>
          <Field label="Issuer URL" hint="Exactly as the provider shows it, for example https://id.example.com." error={errorOf('issuer')}>
            <input value={draft.issuer} inputMode="url" placeholder="https://id.example.com" {...plain} onChange={(e) => set({ issuer: e.target.value })} />
          </Field>
          <ToggleList>
            <ToggleRow label="On" hint="The sign-in page shows the button. kownip tests the connection before it turns the provider on." checked={draft.enabled} onChange={(on) => set({ enabled: on })} />
          </ToggleList>
        </FormGroup>

        <FormGroup title="Client" lead="Make a client for kownip in the provider. Then copy its values here.">
          <FactList label="Redirect URI">
            <FactRow term="Redirect URI">
              {provider?.redirect_uri ? (
                <span className="signin-redirect">
                  <code>{provider.redirect_uri}</code>
                  <CopyButton value={provider.redirect_uri} label="Copy the redirect URI" />
                </span>
              ) : provider ? (
                <span className="signin-redirect-none">
                  The redirect URI shows when the public URL is set. <Link to={PUBLIC_URL_LINK}>Set the public URL</Link>.
                </span>
              ) : (
                <span className="signin-redirect-none">Shows after you save the provider.</span>
              )}
            </FactRow>
          </FactList>
          <Field label="Client ID" error={errorOf('client_id')}>
            <input value={draft.clientId} maxLength={255} autoComplete="off" {...plain} onChange={(e) => set({ clientId: e.target.value })} />
          </Field>
          <Field
            label="Client secret"
            hint={provider?.client_secret_set ? 'A secret is saved. Leave this empty to keep it.' : 'Leave empty if the provider takes clients with no secret.'}
            error={errorOf('client_secret')}
          >
            <input
              type="password"
              value={draft.clientSecret}
              autoComplete="off"
              placeholder={provider?.client_secret_set ? 'Saved. Type to replace.' : ''}
              {...plain}
              onChange={(e) => set({ clientSecret: e.target.value })}
            />
          </Field>
          <Field label="Scopes" wide hint={`Separate them with spaces. The list must contain openid. The default is "${DEFAULT_SCOPES}".`} error={errorOf('scopes')}>
            <input value={draft.scopes} {...plain} onChange={(e) => set({ scopes: e.target.value })} />
          </Field>
        </FormGroup>

        <FormGroup title="New accounts" columns={1} lead="What happens when someone signs in with an account at this provider that no kownip account uses. kownip never matches accounts by email." error={errorOf('unknown_users')}>
          <ChoiceList stacked label="New accounts" choices={UNKNOWN_CHOICES} value={draft.unknownUsers} onChange={(value) => set({ unknownUsers: value as Draft['unknownUsers'] })} />
        </FormGroup>

        <FormGroup title="Connection security" columns={1}>
          <ToggleList>
            <ToggleRow
              label="Allow plain http"
              hint="The client secret and sign-ins go across your network without encryption. Use this only for a provider on a home-network address."
              checked={draft.allowHttp}
              onChange={(on) => set({ allowHttp: on })}
            />
          </ToggleList>
          {errorOf('allow_http') && <span className="mform-error" role="alert">{errorOf('allow_http')}</span>}
          <Field label="CA certificate" hint="Optional. Paste the PEM certificate of your own certificate authority if the provider uses a certificate from it." error={errorOf('ca_cert')}>
            <textarea rows={4} value={draft.caCert} data-mono="" placeholder="-----BEGIN CERTIFICATE-----" {...plain} onChange={(e) => set({ caCert: e.target.value })} />
          </Field>
        </FormGroup>
      </form>

      {provider && deleting === 'ask' && (
        <ConfirmDialog
          tone="danger"
          layer="page"
          title={`Delete ${provider.label}?`}
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onConfirm={() => runDelete(false)}
          onCancel={() => setDeleting(null)}
        >
          <p>The sign-in button goes away. {provider.link_count > 0 ? `${plural(provider.link_count, 'linked account is', 'linked accounts are')} removed.` : ''}</p>
          {provider.pending_count > 0 && <p>{plural(provider.pending_count, 'account that waits', 'accounts that wait')} for approval {provider.pending_count === 1 ? 'is' : 'are'} deleted.</p>}
        </ConfirmDialog>
      )}
      {provider && deleting && deleting !== 'ask' && (
        <ConfirmDialog
          tone="danger"
          layer="page"
          title={`Delete ${provider.label}?`}
          confirmLabel="Remove links too"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onConfirm={() => runDelete(true)}
          onCancel={() => setDeleting(null)}
        >
          <p>{plural(deleting.count, 'person can', 'people can')} sign in only with {provider.label}.</p>
          <p>If you remove their links too, they keep their account but cannot sign in. Give them a sign-in link on the Users page.</p>
        </ConfirmDialog>
      )}
    </Drawer>
  )
}
