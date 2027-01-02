import { useId, useState, type FormEvent } from 'react'
import { ApiError, ChevronIcon, ConfirmDialog, Drawer, Menu, DrawerCancel, useChanged } from '@kow/shared'
import { indexerLastError, indexerPause, useDeleteIndexer, useSaveIndexer, useTestIndexer, type Indexer, type IndexerInput, type IndexerTestResult } from '../api/queries/indexers'
import { kindInfo, useClients } from '../api/queries/downloadClients'
import { SECRET_UNREADABLE_TEXT, indexerErrorText } from '../../queries/releases'
import { LANGUAGE_CHOICES, type MultiLanguage } from '../pages/releaseLanguages'
import { FormRow } from './FormRow'
import { Field, FormGroup, FormNotice, ToggleList, ToggleRow } from './ModalForm'
import './AcquisitionForms.css'

interface IndexerModalProps {
  /** The indexer being edited; omit to add one. */
  indexer?: Indexer
  onClose: () => void
  onSaved: (message: string) => void
}

/** The field moss named in a refusal, and its text. */
interface Refusal { field?: string; text: string }

function refusalFor(error: unknown): Refusal {
  if (error instanceof ApiError) {
    const field = (error.details as { field?: string } | undefined)?.field
    return { field, text: error.message }
  }
  return { text: 'Could not save the indexer.' }
}

/** The fields in the Limits group: a refusal that names one unfolds the group. */
const LIMIT_FIELDS = ['query_limit', 'grab_limit', 'limit_period', 'search_pages', 'cache_minutes']

/** A whole number typed in a field, or `undefined` when it is empty. */
const optionalNumber = (text: string) => (text.trim() === '' ? undefined : Number(text))

/** Categories as typed: numbers split by commas or spaces. */
const parseCategories = (text: string) =>
  text.split(/[\s,]+/).filter(Boolean).map(Number).filter((n) => Number.isInteger(n) && n >= 0)

/** Add or edit a Newznab or Torznab indexer. Test asks the indexer what it supports; a saved indexer keeps the answer.
    Limits, pages and the result cache keep kownip inside the indexer's API allowance. */
export function IndexerModal({ indexer, onClose, onSaved }: IndexerModalProps) {
  const save = useSaveIndexer()
  const remove = useDeleteIndexer()
  const test = useTestIndexer()
  const formId = useId()
  const clientsQ = useClients()
  const [name, setName] = useState(indexer?.name ?? '')
  const [kind, setKind] = useState<IndexerInput['kind']>(indexer?.kind ?? 'newznab')
  const [baseUrl, setBaseUrl] = useState(indexer?.base_url ?? '')
  const [apiPath, setApiPath] = useState(indexer?.api_path ?? '/api')
  const [apiKey, setApiKey] = useState('')
  const [categories, setCategories] = useState((indexer?.categories ?? []).join(', '))
  const [priority, setPriority] = useState(String(indexer?.priority ?? 25))
  const [seeders, setSeeders] = useState(String(indexer?.minimum_seeders ?? 1))
  const [auto, setAuto] = useState(indexer?.enable_automatic_search ?? true)
  const [interactive, setInteractive] = useState(indexer?.enable_interactive_search ?? true)
  const [queryLimit, setQueryLimit] = useState(indexer?.query_limit != null ? String(indexer.query_limit) : '')
  const [grabLimit, setGrabLimit] = useState(indexer?.grab_limit != null ? String(indexer.grab_limit) : '')
  const [period, setPeriod] = useState<NonNullable<IndexerInput['limit_period']>>(indexer?.limit_period ?? 'day')
  const [pages, setPages] = useState(String(indexer?.search_pages ?? 3))
  const [cache, setCache] = useState(String(indexer?.cache_minutes ?? 60))
  const [clientId, setClientId] = useState(indexer?.download_client_id ?? '')
  const [multi, setMulti] = useState<readonly MultiLanguage[]>(indexer?.multi_languages ?? [])
  const [refusal, setRefusal] = useState<Refusal>()
  const [result, setResult] = useState<IndexerTestResult>()
  const [deleting, setDeleting] = useState(false)
  const [limitsOpen, setLimitsOpen] = useState(indexer?.query_limit != null || indexer?.grab_limit != null)

  const input = (): IndexerInput => ({
    name: name.trim(),
    kind,
    base_url: baseUrl.trim(),
    api_path: apiPath.trim() || '/api',
    // An empty key on an edit keeps the stored one.
    ...(apiKey || !indexer ? { api_key: apiKey } : {}),
    categories: parseCategories(categories),
    priority: Number(priority) || 25,
    minimum_seeders: Number(seeders) || 0,
    enable_automatic_search: auto,
    enable_interactive_search: interactive,
    // The form has no RSS switch yet: keep the stored value (moss's default for a new indexer).
    rss: indexer?.rss ?? true,
    ...(optionalNumber(queryLimit) !== undefined ? { query_limit: optionalNumber(queryLimit) } : {}),
    ...(optionalNumber(grabLimit) !== undefined ? { grab_limit: optionalNumber(grabLimit) } : {}),
    limit_period: period,
    search_pages: Number(pages) || 3,
    cache_minutes: cache.trim() === '' ? 60 : Number(cache),
    ...(clientId ? { download_client_id: clientId } : {}),
    ...(multi.length > 0 ? { multi_languages: [...multi] } : {}),
    // The form has no fields for these: a save that leaves them out would clear them.
    ...(indexer?.extra_query ? { extra_query: indexer.extra_query } : {}),
    ...(indexer?.tags?.length ? { tags: indexer.tags } : {}),
  })
  const changed = useChanged(input())
  // A refusal that names a limit unfolds the Limits group, so its line shows.
  const refuse = (r: Refusal) => { setRefusal(r); if (LIMIT_FIELDS.includes(r.field ?? '')) setLimitsOpen(true) }
  const edit = () => { setRefusal(undefined); setResult(undefined) }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!name.trim()) return setRefusal({ field: 'name', text: 'Give the indexer a name.' })
    save.mutate(
      { indexer: input(), existing: indexer?.id },
      { onSuccess: (saved) => onSaved(indexer ? `Saved ${saved.name}.` : `Added ${saved.name}.`), onError: (e) => refuse(refusalFor(e)) },
    )
  }

  const runTest = () => {
    setRefusal(undefined)
    test.mutate({ ...input(), ...(indexer ? { id: indexer.id } : {}) }, { onSuccess: setResult, onError: (e) => refuse(refusalFor(e)) })
  }

  const errorOf = (field: string) => (refusal?.field === field ? refusal.text : undefined)
  const title = indexer ? `Edit ${indexer.name}` : 'Add Indexer'
  const protocol = kind === 'newznab' ? 'usenet' : 'torrent'
  const clients = (clientsQ.data?.items ?? []).filter((c) => kindInfo(c.kind).protocol === protocol)
  const pause = indexer && indexerPause(indexer.status)
  const lastError = indexer && indexerLastError(indexer.status)
  // Identifiers: no capitals, corrections or spell check added by the keyboard.
  const plain = { autoCapitalize: 'none', autoCorrect: 'off', spellCheck: false } as const

  const notice = result
    ? <FormNotice tone={result.ok ? 'positive' : 'negative'}>
        {result.ok
          ? `The indexer answered.${result.caps?.server_title ? ` ${result.caps.server_title}.` : ''}`
          : `The test failed. ${result.error ? indexerErrorText(result.error, 'test') : 'The indexer did not answer.'}`}
      </FormNotice>
    : refusal && !refusal.field && <FormNotice tone="negative">{refusal.text}</FormNotice>

  const footer = (
    <>
      {notice}
      {indexer && <button className="btn danger drawer-foot-start" type="button" onClick={() => setDeleting(true)}>Delete</button>}
      <button className="btn" type="button" onClick={runTest} disabled={test.isPending}>{test.isPending ? 'Testing…' : 'Test'}</button>
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={save.isPending}>{save.isPending ? 'Saving…' : 'Save'}</button>
    </>
  )

  return (
    <Drawer title={title} description="kownip searches this feed for releases." onClose={onClose} unsaved={changed && !save.isPending && !remove.isPending} variant="modal" className="acq-form-modal" footer={footer}>
      <form id={formId} className="mform" onSubmit={submit} aria-label={title}>
        {indexer?.secret_problem === 'secret_unreadable' && <FormNotice tone="warning">{SECRET_UNREADABLE_TEXT}</FormNotice>}
        {pause && (
          <FormNotice tone="warning">
            {pause}.{lastError ? ` ${lastError}` : ''} A passing test resumes it.
          </FormNotice>
        )}
        <FormGroup title="Connection">
          <Field label="Name" error={errorOf('name')}>
            <input value={name} maxLength={100} onChange={(e) => { setName(e.target.value); edit() }} data-autofocus="" />
          </Field>
          <Field label="Kind" error={errorOf('kind')}>
            <select value={kind} onChange={(e) => { setKind(e.target.value as IndexerInput['kind']); edit() }}>
              <option value="newznab">Newznab (Usenet)</option>
              <option value="torznab">Torznab (torrents)</option>
            </select>
          </Field>
          <Field label="URL" wide hint="A Prowlarr feed works too, for example http://prowlarr:9696/1." error={errorOf('base_url')}>
            <input value={baseUrl} inputMode="url" {...plain} placeholder="https://indexer.example" onChange={(e) => { setBaseUrl(e.target.value); edit() }} />
          </Field>
          <Field label="API Key" error={errorOf('api_key')}>
            <input type="password" value={apiKey} autoComplete="off" placeholder={indexer?.api_key_set ? 'Saved. Type to replace.' : ''} onChange={(e) => { setApiKey(e.target.value); edit() }} />
          </Field>
          <Field label="API Path" error={errorOf('api_path')}>
            <input value={apiPath} {...plain} onChange={(e) => { setApiPath(e.target.value); edit() }} />
          </Field>
        </FormGroup>

        <FormGroup title="Search">
          <Field label="Categories" wide hint="Newznab category numbers. Empty searches every category." error={errorOf('categories')}>
            <input value={categories} inputMode="numeric" {...plain} placeholder="2000, 5000" onChange={(e) => { setCategories(e.target.value); edit() }} />
          </Field>
          <Field label="Priority" hint="1 is first." error={errorOf('priority')}>
            <input type="number" min={1} max={50} value={priority} onChange={(e) => { setPriority(e.target.value); edit() }} />
          </Field>
          {kind === 'torznab' && (
            <Field label="Minimum Seeders" error={errorOf('minimum_seeders')}>
              <input type="number" min={0} value={seeders} onChange={(e) => { setSeeders(e.target.value); edit() }} />
            </Field>
          )}
          <FormRow stacked label="Languages of MULTi Releases" error={errorOf('multi_languages')}
            hint="What a release of this indexer is in when its name says MULTi. With none, the word adds no language.">
            <Menu label="Languages of MULTi Releases" selection="multiple" closeOnSelect={false} alignStart triggerClassName="kow-select is-field"
              triggerLabel={`Languages of MULTi Releases: ${multi.join(', ') || 'None'}`}
              items={LANGUAGE_CHOICES.map((name) => ({ label: name, checked: multi.includes(name),
                // In the order of the list, whatever the order of the picks.
                onSelect: () => { setMulti(LANGUAGE_CHOICES.filter((each) => multi.includes(each) !== (each === name))); edit() } }))}>
              <span className="kow-select-v">{multi.join(', ') || 'None'}</span><ChevronIcon />
            </Menu>
          </FormRow>
          <Field label="Download Client" wide hint="Grabs from this indexer go here." error={errorOf('download_client_id')}>
            <select value={clientId} onChange={(e) => { setClientId(e.target.value); edit() }}>
              <option value="">The First {protocol === 'usenet' ? 'Usenet' : 'torrent'} client</option>
              {clients.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
              {clientId && !clients.some((c) => c.id === clientId) && <option value={clientId}>A Client of the Other Kind</option>}
            </select>
          </Field>
          <ToggleList>
            <ToggleRow label="Automatic Search" hint="Used when kownip searches by itself." checked={auto} onChange={(on) => { setAuto(on); edit() }} />
            <ToggleRow label="Interactive Search" hint="Used when you open Manual Search on a title." checked={interactive} onChange={(on) => { setInteractive(on); edit() }} />
          </ToggleList>
        </FormGroup>

        <FormGroup
          title="Limits"
          columns={3}
          fold={{ open: limitsOpen, onToggle: () => setLimitsOpen(!limitsOpen) }}
          lead="Your indexer account may allow only so many API requests and downloads. kownip stops before it gets there. Leave a limit empty for none."
        >
          <Field label="Requests" hint="Each result page counts as one." error={errorOf('query_limit')}>
            <input type="number" min={1} value={queryLimit} placeholder="No Limit" onChange={(e) => { setQueryLimit(e.target.value); edit() }} />
          </Field>
          <Field label="Grabs" hint="Files downloaded from the indexer." error={errorOf('grab_limit')}>
            <input type="number" min={1} value={grabLimit} placeholder="No Limit" onChange={(e) => { setGrabLimit(e.target.value); edit() }} />
          </Field>
          <Field label="Per" error={errorOf('limit_period')}>
            <select value={period} onChange={(e) => { setPeriod(e.target.value as typeof period); edit() }}>
              <option value="day">24 hours</option>
              <option value="hour">Hour</option>
            </select>
          </Field>
          <Field label="Result Pages" hint="Read per search. Fewer pages use fewer requests." error={errorOf('search_pages')}>
            <input type="number" min={1} max={10} value={pages} onChange={(e) => { setPages(e.target.value); edit() }} />
          </Field>
          <Field label="Keep Results for" hint="Minutes. A failed download tries the next release from these without asking again. 0 turns it off." error={errorOf('cache_minutes')}>
            <input type="number" min={0} max={1440} value={cache} onChange={(e) => { setCache(e.target.value); edit() }} />
          </Field>
        </FormGroup>
      </form>
      {deleting && indexer && (
        <ConfirmDialog
          tone="danger"
          layer="page"
          title={`Delete ${indexer.name}?`}
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onConfirm={() => remove.mutate(indexer.id, { onSuccess: () => onSaved(`Deleted ${indexer.name}.`), onError: (e) => { setDeleting(false); refuse(refusalFor(e)) } })}
          onCancel={() => setDeleting(false)}
        >
          <p>kownip no longer searches this indexer.</p>
        </ConfirmDialog>
      )}
    </Drawer>
  )
}
