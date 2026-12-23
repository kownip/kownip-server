import { useId, useState, type FormEvent } from 'react'
import { Drawer, useToast, DrawerCancel, useChanged } from '@kow/shared'
import { useSaveClient, useTestClient, type DownloadClient, type DownloadClientInput, type DownloadClientTestResult } from '../../api/queries/downloadClients'
import type { Downloader, DownloaderMode } from '../../api/queries/downloader'
import { Field, FormGroup, FormNotice } from '../../components/ModalForm'
import { TestNotice, refusalFor, type Refusal } from '../../components/clientWrites'
import '../../components/AcquisitionForms.css'
import { downloaderPath } from '../../components/navItems'
import { useNavigate } from '../../router'
import { FLAVOURS } from './flavours'
import { AccountFields } from './settings/AccountFields'
import { ACCOUNT_FIELDS, accountFormOf, accountInput, accountProblems, type AccountForm } from './settings/accountModel'
import { useDraft } from './settings/useDraft'

/** The label as a name no other client has: `Usenet download`, else `Usenet download 2`, and so on. */
export function freeName(label: string, clients: readonly Pick<DownloadClient, 'name'>[]): string {
  const taken = new Set(clients.map((c) => c.name.toLowerCase()))
  if (!taken.has(label.toLowerCase())) return label
  let n = 2
  while (taken.has(`${label} ${n}`.toLowerCase())) n += 1
  return `${label} ${n}`
}

/** Makes one of kownip's own downloaders, in the style of its settings. Its kind and mode are chosen before and never
    change. A Usenet downloader needs its first account (the primary); more come later in its settings. Add opens the
    new downloader's page. */
export function CreateDownloaderModal({ kind, mode, clients, onClose }: {
  kind: Downloader['kind']
  mode: DownloaderMode
  clients: readonly DownloadClient[]
  onClose: () => void
}) {
  const toast = useToast()
  const navigate = useNavigate()
  const formId = useId()
  const save = useSaveClient()
  const test = useTestClient()
  const label = FLAVOURS[`${kind}_${mode}`].label
  const [name, setName] = useState(() => freeName(label, clients))
  const account = useDraft(accountFormOf())
  const changed = useChanged([name, account.value])
  const [refusal, setRefusal] = useState<Refusal>()
  const [result, setResult] = useState<DownloadClientTestResult>()
  const [tried, setTried] = useState(false)
  const usenet = kind === 'usenet'

  const local = usenet ? accountProblems(account.value) : {}
  const nameProblem = name.trim() ? undefined : 'Type a name.'
  const refused = refusal?.field
  const accountField = refused?.startsWith('accounts') ? (ACCOUNT_FIELDS[refused.split('.').at(-1) ?? ''] ?? refused.split('.').at(-1)) : undefined
  const errorOf = (field: keyof AccountForm) => (tried ? local[field] : undefined) ?? (accountField === field ? refusal?.text : undefined)
  const nameError = (tried ? nameProblem : undefined) ?? (refused === 'name' ? refusal?.text : undefined)
  const footerRefusal = refusal && refused !== 'name' && !(accountField && accountField in account.value) ? refusal.text : undefined

  const input = (): DownloadClientInput => ({
    name: name.trim(),
    kind,
    mode,
    ...(usenet ? { accounts: [accountInput(account.value)] } : {}),
  })
  const edit = () => { setRefusal(undefined); setResult(undefined) }
  const submit = (event: FormEvent) => {
    event.preventDefault()
    setTried(true)
    if (nameProblem || Object.keys(local).length > 0) return
    save.mutate({ client: input() }, {
      onSuccess: (saved) => { toast(`Added ${saved.name}.`); onClose(); navigate(downloaderPath(saved.id)) },
      onError: (e) => setRefusal(refusalFor(e, 'downloader')),
    })
  }
  const runTest = () => {
    edit()
    test.mutate(input(), { onSuccess: setResult, onError: (e) => setRefusal(refusalFor(e, 'downloader')) })
  }

  const footer = (
    <>
      {result ? <TestNotice result={result} builtin /> : footerRefusal && <FormNotice tone="negative">{footerRefusal}</FormNotice>}
      {usenet && <button className="btn" type="button" onClick={runTest} disabled={test.isPending}>{test.isPending ? 'Testing…' : 'Test'}</button>}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={save.isPending}>{save.isPending ? 'Adding…' : 'Add'}</button>
    </>
  )

  return (
    <Drawer title={`Add ${label}`} description="kownip's own downloader. Its kind cannot change later." variant="modal" className="acq-form-modal dlr-create" onClose={onClose} unsaved={changed && !save.isPending} footer={footer}>
      <form id={formId} className="mform" onSubmit={submit} noValidate aria-label={`Add ${label}`}>
        <FormGroup title="Downloader">
          <div className="mform-wide">
            <Field label="Name" error={nameError}>
              <input value={name} maxLength={100} autoComplete="off" data-autofocus="" onChange={(e) => { setName(e.target.value); edit() }} />
            </Field>
          </div>
        </FormGroup>
        {usenet && (
          <FormGroup title="Primary account" lead="Your Usenet provider's server and sign-in. You can add fallback accounts later.">
            <AccountFields form={account.value} set={(patch) => { account.set(patch); edit() }} errorOf={errorOf} passwordSaved={false} priority={false} />
          </FormGroup>
        )}
      </form>
    </Drawer>
  )
}
