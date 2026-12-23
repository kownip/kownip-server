import { useId, useState, type FormEvent } from 'react'
import { AddIcon, ApiError, DrawerCancel, Pill, usePhoneLayout, useToast } from '@kow/shared'
import { useClients, useTestClient, type DownloadClientTestResult } from '../../../api/queries/downloadClients'
import { downloaderInput, type DownloadClientAccount, type DownloadClientAccountInput, type Downloader, type UsenetAccountState } from '../../../api/queries/downloader'
import { FormBack, FormGroup, FormNotice } from '../../../components/ModalForm'
import { TestNotice, refusalFor, useClientWrites, type Refusal } from '../../../components/clientWrites'
import { ACCOUNT_STATE, accountRoles, connectionsText, sameAccountElsewhere, sharedAccountHint, sharesText } from '../downloaderModel'
import { AccountFields } from './AccountFields'
import { InFooter, useReportDirty } from './SectionFooter'
import { ACCOUNT_FIELDS, accountFormOf, accountInput, accountProblems, nextPriority, withAccount, withoutAccount, type AccountForm } from './accountModel'
import { useDraft } from './useDraft'

/** The Usenet accounts of a downloader, in the order kownip asks them, and the form of one. `account` is the account the
    form is for (`new`: a new one). `live` is what each account does now, by id. */
export function AccountsSection({ client, live, account, onEdit }: {
  client: Downloader
  live: readonly UsenetAccountState[]
  account: string | null
  onEdit: (id: string | null) => void
}) {
  const accounts = client.accounts ?? []
  const editing = account === 'new' ? 'new' : accounts.find((a) => a.id === account)
  if (editing) {
    return <AccountEditor key={account} client={client} account={editing === 'new' ? undefined : editing} onBack={() => onEdit(null)} />
  }
  return <AccountList client={client} live={live} onEdit={onEdit} />
}

/** What a downloader sends to test one account: the downloader with that account alone. */
const testInput = (client: Downloader, account: DownloadClientAccountInput) => ({ ...downloaderInput(client), id: client.id, accounts: [account] })

function AccountList({ client, live, onEdit }: { client: Downloader; live: readonly UsenetAccountState[]; onEdit: (id: string | null) => void }) {
  const clients = useClients().data?.items ?? []
  return (
    <FormGroup title="Accounts" lead="The Usenet provider accounts this downloader uses. kownip asks the primary first, and a fallback only for what the accounts before it miss." columns={1}>
      <ul className="dlr-set-list" aria-label="Accounts">
        {accountRoles(client.accounts ?? []).map(({ account, role, shares }) => (
          <AccountRow
            key={account.id}
            client={client}
            account={account}
            role={role}
            shares={sharesText(shares)}
            hint={sharedAccountHint(sameAccountElsewhere(account, client.id, clients))}
            live={live.find((l) => l.id === account.id)}
            onEdit={() => onEdit(account.id)}
          />
        ))}
        <li>
          <button type="button" className="dlr-set-add" onClick={() => onEdit('new')}><AddIcon />Add account</button>
        </li>
      </ul>
      <InFooter><DrawerCancel>Close</DrawerCancel></InFooter>
    </FormGroup>
  )
}

function AccountRow({ client, account, role, shares, hint, live, onEdit }: {
  client: Downloader
  account: DownloadClientAccount
  role: string
  shares: string | null
  hint: string | null
  live: UsenetAccountState | undefined
  onEdit: () => void
}) {
  const test = useTestClient()
  const [result, setResult] = useState<DownloadClientTestResult | string>()
  const state = account.enabled ? live && ACCOUNT_STATE[live.state] : ACCOUNT_STATE.disabled
  const parts = [
    `${account.host}:${account.port}`,
    account.use_tls ? 'TLS' : 'Not encrypted',
    live && account.enabled ? connectionsText(live.connections) : `${account.connections} connections`,
    shares,
  ].filter(Boolean)
  const run = () => {
    setResult(undefined)
    test.mutate(testInput(client, accountInput(accountFormOf(account), account)), {
      onSuccess: setResult,
      onError: (e) => setResult(e instanceof ApiError ? e.message : 'Could not test the account.'),
    })
  }
  return (
    <li className="dlr-set-row" data-material="well" data-state={account.enabled ? live?.state : 'disabled'}>
      <button type="button" className="dlr-set-open" aria-label={`Edit ${account.name}`} onClick={onEdit}>
        <span className="dlr-set-line">
          <span className="dlr-set-role">{role}</span>
          <span className="dlr-set-name">{account.name}</span>
          {state && <Pill tone={state.tone}>{state.word}</Pill>}
        </span>
        <span className="dlr-set-meta">{parts.join(' · ')}</span>
        {hint && <span className="dlr-set-hint">{hint}</span>}
      </button>
      <button type="button" className="btn" disabled={test.isPending} aria-label={`Test ${account.name}`} onClick={run}>{test.isPending ? 'Testing…' : 'Test'}</button>
      {result && (
        <div className="dlr-set-result">
          {typeof result === 'string' ? <FormNotice tone="negative">{result}</FormNotice> : <TestNotice result={result} builtin />}
        </div>
      )}
    </li>
  )
}

/** The form of one account. A save sends the downloader with its whole list of accounts, this one changed or added. */
function AccountEditor({ client, account, onBack }: { client: Downloader; account?: DownloadClientAccount; onBack: () => void }) {
  const toast = useToast()
  const formId = useId()
  const test = useTestClient()
  const draft = useDraft(accountFormOf(account, nextPriority(client.accounts ?? [])))
  const [refusal, setRefusal] = useState<Refusal>()
  const [result, setResult] = useState<DownloadClientTestResult>()
  const [tried, setTried] = useState(false)
  useReportDirty(draft.dirty)
  const form = draft.value
  const writes = useClientWrites({
    client,
    what: 'account',
    onSaved: () => { toast(account ? `Saved ${form.name.trim() || form.host.trim()}.` : `Added ${form.name.trim() || form.host.trim()}.`); onBack() },
    onRefused: setRefusal,
  })
  const removal = useClientWrites({
    client,
    what: 'account',
    onSaved: () => { toast(`Removed ${account?.name ?? 'the account'}.`); onBack() },
    onRefused: setRefusal,
  })

  const set = (patch: Partial<AccountForm>) => { draft.set(patch); setRefusal(undefined); setResult(undefined) }
  const local = accountProblems(form)
  const refusedField = refusal?.field ? refusedAccountField(refusal.field) : undefined
  const errorOf = (field: keyof AccountForm) => (tried ? local[field] : undefined) ?? (refusedField === field ? refusal?.text : undefined)
  const footerRefusal = refusal && !refusedField ? refusal.text : undefined
  const only = (client.accounts ?? []).length <= 1

  const submit = (event: FormEvent) => {
    event.preventDefault()
    setTried(true)
    if (Object.keys(local).length > 0) return
    writes.save({ ...downloaderInput(client), accounts: withAccount(client, accountInput(form, account)) })
  }
  const runTest = () => {
    setRefusal(undefined)
    test.mutate(testInput(client, accountInput(form, account)), { onSuccess: setResult, onError: (e) => setRefusal(refusalFor(e, 'account')) })
  }
  const remove = () => {
    if (!account) return
    // A removal is a save of the list without the account. It asks when it leaves files without a Usenet provider.
    removal.save({ ...downloaderInput(client), accounts: withoutAccount(client, account.id) })
  }
  const title = account ? `Edit ${account.name}` : 'Add an account'
  // On a phone the footer holds Test, Cancel and Save on one row; Remove goes under the fields.
  const phone = usePhoneLayout()
  const removeButton = account && (
    <button className={phone ? 'btn danger' : 'btn danger drawer-foot-start'} type="button" disabled={only || removal.saving}
      title={only ? 'A Usenet downloader needs at least one account.' : undefined} onClick={remove}>
      {removal.saving ? 'Removing…' : 'Remove'}
    </button>
  )

  return (
    <>
      <form id={formId} className="mform" onSubmit={submit} noValidate aria-label={title}>
        <FormBack onClick={onBack}>Accounts</FormBack>
        <FormGroup title={title} lead="The host, port, user name and password are your Usenet provider's.">
          <AccountFields form={form} set={set} errorOf={errorOf} passwordSaved={!!account?.password_set} self={client.id} />
        </FormGroup>
        {phone && removeButton && <div className="dlr-set-remove">{removeButton}</div>}
      </form>
      <InFooter>
        {result
          ? <TestNotice result={result} builtin />
          : footerRefusal && <FormNotice tone="negative">{footerRefusal}</FormNotice>}
        {!phone && removeButton}
        <button className="btn" type="button" onClick={runTest} disabled={test.isPending}>{test.isPending ? 'Testing…' : 'Test'}</button>
        <button className="btn" type="button" onClick={onBack}>Cancel</button>
        <button className="btn primary" type="submit" form={formId} disabled={writes.saving}>{writes.saving ? 'Saving…' : 'Save'}</button>
      </InFooter>
      {writes.dialog}
      {removal.dialog}
    </>
  )
}

/** The form's field for a refusal: `accounts.2.host` is `host`. A field of the downloader itself is not the form's. */
function refusedAccountField(field: string): keyof AccountForm | undefined {
  if (!field.startsWith('accounts')) return undefined
  const last = field.split('.').at(-1) ?? ''
  const name = ACCOUNT_FIELDS[last] ?? last
  return name in accountFormOf() ? (name as keyof AccountForm) : undefined
}
