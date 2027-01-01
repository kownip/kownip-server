import { useClients } from '../../../api/queries/downloadClients'
import { Field, FormNotice, ToggleList, ToggleRow } from '../../../components/ModalForm'
import { sameAccountElsewhere, sharedAccountHint } from '../downloaderModel'
import { DEFAULT_CONNECTIONS, type AccountForm } from './accountModel'

/** The fields of one Usenet account: the provider's server and sign-in, the connections, the priority and on or off.
    `self` is the downloader the account belongs to (none while it is made): another downloader that signs in to the
    same account gets a hint, because the provider counts the connections of both. */
export function AccountFields({ form, set, errorOf, passwordSaved, self, priority = true }: {
  form: AccountForm
  set: (patch: Partial<AccountForm>) => void
  errorOf: (field: keyof AccountForm) => string | undefined
  passwordSaved: boolean
  self?: string
  /** Whether the priority shows: the first account of a new downloader is its primary. */
  priority?: boolean
}) {
  const clients = useClients()
  const hint = sharedAccountHint(sameAccountElsewhere(form, self ?? '', clients.data?.items ?? []))
  // Identifiers: no capitals, corrections or spell check added by the keyboard.
  const plain = { autoCapitalize: 'none', autoCorrect: 'off', spellCheck: false } as const
  return (
    <>
      <div className="mform-wide">
        <Field label="Account Name" hint="Shown in the account list, the warnings and the jobs. Empty uses the host." error={errorOf('name')}>
          <input value={form.name} maxLength={100} placeholder={form.host.trim() || 'Provider'} autoComplete="off" onChange={(e) => set({ name: e.target.value })} />
        </Field>
      </div>
      <Field label="Host" error={errorOf('host')}>
        <input value={form.host} {...plain} placeholder="news.example.com" onChange={(e) => set({ host: e.target.value })} />
      </Field>
      <Field label="Port" error={errorOf('port')}>
        <input type="number" min={1} max={65535} value={form.port} onChange={(e) => set({ port: e.target.value })} />
      </Field>
      <Field label="User Name" error={errorOf('username')}>
        <input value={form.username} autoComplete="off" {...plain} onChange={(e) => set({ username: e.target.value })} />
      </Field>
      <Field label="Password" error={errorOf('password')}>
        <input type="password" value={form.password} autoComplete="new-password" placeholder={passwordSaved ? 'Saved. Type to replace.' : ''} onChange={(e) => set({ password: e.target.value })} />
      </Field>
      <Field label="Connections" hint="Match your provider's plan." error={errorOf('connections')}>
        <input type="number" min={1} max={200} value={form.connections} placeholder={String(DEFAULT_CONNECTIONS)} onChange={(e) => set({ connections: e.target.value })} />
      </Field>
      {priority && (
        <Field label="Priority" hint="0 is the primary. A higher number is a fallback. The same number shares the load." error={errorOf('priority')}>
          <input type="number" min={0} max={99} value={form.priority} onChange={(e) => set({ priority: e.target.value })} />
        </Field>
      )}
      <ToggleList>
        <ToggleRow label="Use TLS" checked={form.tls} onChange={(tls) => set({ tls })} />
        <ToggleRow label="Enabled" hint="kownip uses only an account that is on." checked={form.enabled} onChange={(enabled) => set({ enabled })} />
      </ToggleList>
      {hint && <div className="mform-wide"><FormNotice tone="warning">{hint}</FormNotice></div>}
    </>
  )
}
