import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from 'react'
import { ApiError, DrawerCancel, Preview, Checkbox, Segmented, Spinner, describeError, useToast } from '@kow/shared'
import { type AddedLibraries, type LibraryImportPreview, useAddLibraries, useDetectFolder } from '../api/queries/libraries'
import { useSettings } from '../api/queries/settings'
import { settingsKey } from './settingsModel'
import { FolderPicker } from './FolderPicker'
import { describeSchedule, durationSeconds } from './scheduleModel'
import { FormNotice } from '../components/ModalForm'
import { ScheduleInput } from '../components/ScheduleInput'
import {
  DEFAULT_OPTIONS,
  foundText,
  finalName,
  addedText,
  importRequest,
  problemsOf,
  rowFor,
  type ImportOptions,
  type Kind,
  type RowEdit,
} from './importModel'
import '../components/ListPage.css'

/** Branch on `error.code`, never on the message (API.md). Unknown codes still say what happened. */
function messageFor(error: unknown): string {
  if (error instanceof ApiError) {
    switch (error.code) {
      case 'library_exists':
        return 'Another library already uses that folder.'
      case 'invalid_root_path':
        return 'Kownip cannot use that folder. Use an absolute path to an existing directory it can read.'
      case 'invalid_name':
        return 'Kownip refused that name. Keep it under 200 characters.'
      case 'invalid_scan_interval':
        return 'That scan interval is not valid.'
      case 'invalid_kind':
        return 'Pick Movies or Series.'
      case 'invalid_items':
        return 'Pick between 1 and 200 folders.'
      case 'permission_denied':
        return 'Kownip cannot read that folder.'
      case 'path_not_found':
        return 'That folder does not exist.'
      default:
        return describeError(error, '').message
    }
  }
  return describeError(error, '').message
}

type StepId = 'folder' | 'details' | 'libraries' | 'options'
type Mode = 'single' | 'multi'

const LABELS: Record<StepId, string> = {
  folder: 'Folder',
  details: 'Name and Type',
  libraries: 'Libraries',
  options: 'Options',
}
const stepsFor = (mode: Mode): StepId[] => ['folder', mode === 'multi' ? 'libraries' : 'details', 'options']

const KINDS: { value: Kind; label: string; hint: string }[] = [
  { value: 'movies', label: 'Movies', hint: 'One folder or file per movie.' },
  { value: 'shows', label: 'Series', hint: 'Shows with seasons and episodes.' },
]
/** "detected that it's a Movie library", softened when the detector was less sure. */
function detectedLine(d: LibraryImportPreview): string {
  const what = `${d.kind === 'shows' ? 'a Series' : 'a Movie'} library`
  if (d.confidence === 'high') return `detected that it's ${what}.`
  if (d.confidence === 'medium') return `think it's probably ${what}.`
  return `are not sure, but it might be ${what}.`
}
/** What the folder stage says about the folder that is open: the kind moss guessed for a single library, softened when
    it was less sure, or that there is no video to go on. A folder of libraries and one that is already a library have
    their own lines. */
function peekKindLine(d: LibraryImportPreview): string {
  if (d.shape === 'empty' || !d.kind) return 'No video files found here yet, so you will pick the type yourself.'
  const what = `${d.kind === 'shows' ? 'a Series' : 'a Movie'} library`
  const lead = d.confidence === 'high' ? `Looks like ${what}.` : d.confidence === 'medium' ? `Probably ${what}.` : `Might be ${what}.`
  return `${lead} ${sentence(d.reason)}`
}
const sentence = (text: string) => (/[.!?]$/.test(text.trim()) ? text.trim() : `${text.trim()}.`)
const kindWord = (k: Kind) => (k === 'shows' ? 'Series' : 'Movies')

const focusOnShow = (el: HTMLElement | null) => el?.focus()

interface CreateLibraryWizardProps {
  onClose: () => void
}

/** Add libraries, a stage at a time. The folder comes first: moss looks inside it and the next stage arrives filled
    in, for one library (name and type) or, when the folder holds several, for each of them. A toast says what was
    added; what did not work stays on screen until the person has read it. Closing the wizard while it adds stops
    nothing: the toast then says everything. */
export function CreateLibraryWizard({ onClose }: CreateLibraryWizardProps) {
  const toast = useToast()
  const open = useRef(false)
  useEffect(() => { open.current = true; return () => { open.current = false } }, [])
  /** Set by the first submit, before React draws the disabled button, so a fast second one sends nothing. */
  const adding = useRef(false)
  const add = useAddLibraries({
    onAdded: (added) => {
      adding.current = false
      const problems = problemsOf(added)
      if (open.current && problems.length > 0) return setOutcome(added)
      const several = mode === 'multi'
      const said = [addedText(added, several), ...problems.map((p) => (several ? `${p.name}: ${p.text}` : p.text))].join(' ')
      toast(said, problems.length > 0 ? { sticky: true, lasting: true, action: { label: 'Got It', onClick: () => undefined } } : { lasting: true })
      if (open.current) onClose()
    },
    onError: (e) => {
      adding.current = false
      if (!open.current) toast(`Nothing was added. ${messageFor(e)}`, { lasting: true })
    },
  })
  const detect = useDetectFolder()
  const detectRef = useRef(detect)
  useEffect(() => { detectRef.current = detect })
  const [peek, setPeek] = useState<{ path: string; preview?: LibraryImportPreview }>()
  const formId = useId()
  const kindName = useId()
  const soonId = useId()
  const detectId = useId()
  const [idx, setIdx] = useState(0)
  const [reached, setReached] = useState(0)
  const [folder, setFolder] = useState('')
  /** The folder the browser opened at: one that was chosen since is a change to ask about. */
  const [firstFolder, setFirstFolder] = useState<string>()
  const folderNow = useRef('')
  const settings = useSettings()
  const mediaValue = settings.data?.items.find((s) => settingsKey(s.key) === 'KOWNIP_MEDIA_DIR')?.value
  const mediaDir = typeof mediaValue === 'string' && mediaValue.startsWith('/') ? mediaValue : undefined
  const [detected, setDetected] = useState<LibraryImportPreview>()
  const [detectedFor, setDetectedFor] = useState('')
  const [looking, setLooking] = useState(false)
  const [mode, setMode] = useState<Mode>('single')
  const [name, setName] = useState('')
  const [kind, setKind] = useState<Kind>('movies')
  const [edits, setEdits] = useState<Record<string, RowEdit>>({})
  const [options, setOptions] = useState<ImportOptions>(DEFAULT_OPTIONS)
  const [scanSchedule, setScanSchedule] = useState('6h')
  const [scheduleOk, setScheduleOk] = useState(true)
  const [scanAfter, setScanAfter] = useState(true)
  const [metadata, setMetadata] = useState(true)
  const [segments, setSegments] = useState(true)
  const [advanced, setAdvanced] = useState(false)
  const [formError, setFormError] = useState<string>()
  const [outcome, setOutcome] = useState<AddedLibraries>()

  const steps = stepsFor(mode)
  const step = steps[idx]!
  const last = idx === steps.length - 1
  const error = formError ?? (add.error ? messageFor(add.error) : undefined)
  const pending = add.isPending

  const rows = (detected?.shape === 'collection' ? detected.items : []).map((c) => rowFor(c, edits[c.root_path], options))
  const chosen = rows.filter((r) => r.selected)
  const pickable = rows.filter((r) => !r.candidate.existing_library)
  // A folder holding both movie and series folders cannot be one library: it would be one kind or the other, and wrong.
  const mixed = new Set((detected?.items ?? []).flatMap((c) => (c.kind ? [c.kind] : []))).size > 1

  const edit = () => {
    setFormError(undefined)
    if (add.isError) add.reset()
  }

  const pickFolder = useCallback((path: string | undefined) => {
    folderNow.current = path ?? ''
    setFolder(path ?? '')
    if (path) setFirstFolder((first) => first ?? path)
    setFormError(undefined)
  }, [])

  /** The reason a stage cannot be left yet, if any. */
  const blocker = (id: StepId): string | undefined => {
    if (id === 'folder' && !folder.startsWith('/')) return 'Type or open a folder that exists on the server.'
    if (id === 'details') {
      const trimmed = name.trim()
      if (!trimmed) return 'Give the library a name.'
      if (trimmed.length > 200) return 'Keep the name under 200 characters.'
    }
    if (id === 'options' && !scheduleOk) return 'Fix the scan schedule first.'
    if (id === 'libraries' && chosen.length === 0) return 'Choose at least one folder to add.'
    return undefined
  }

  const go = (to: number) => {
    setIdx(to)
    setReached((r) => Math.max(r, to))
    setFormError(undefined)
  }

  /** Looks inside the folder, fills the next stage from what it finds, then moves on. */
  const lookInside = async () => {
    if (detectedFor === folder) return go(1)
    setLooking(true)
    try {
      const d = await detect(folder)
      // The person opened another folder while this one was checked: the answer is not about it.
      if (folderNow.current !== folder) return
      if (d.existing_library) {
        setFormError(`This folder is already the library “${d.existing_library.name}”. Pick a different folder.`)
        return
      }
      setDetected(d)
      setDetectedFor(folder)
      setMode(d.shape === 'collection' ? 'multi' : 'single')
      setName(d.name)
      setKind(d.kind ?? 'movies')
      setEdits({})
      setReached(1)
      go(1)
    } catch (e) {
      if (folderNow.current === folder) setFormError(messageFor(e))
    } finally {
      setLooking(false)
    }
  }

  // While the folder stage is open, quietly look inside whatever folder is typed or opened and say what it is.
  useEffect(() => {
    if (!folder.startsWith('/')) return
    let live = true
    const timer = setTimeout(() => {
      detectRef.current(folder).then(
        (d) => { if (live) setPeek({ path: folder, preview: d }) },
        // A folder that cannot be checked says nothing here: Next checks it again and says why.
        () => { if (live) setPeek({ path: folder }) },
      )
    }, 350)
    return () => { live = false; clearTimeout(timer) }
  }, [folder])
  const peeked = peek?.path === folder ? peek.preview : undefined
  /** The one loading state of the folder stage, for the quiet look and for the one that Next asks for. */
  const checking = looking || (folder.startsWith('/') && peek?.path !== folder)

  const next = () => {
    const why = blocker(step)
    if (why) return setFormError(why)
    if (step === 'folder') return void lookInside()
    go(idx + 1)
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (adding.current) return
    if (!last) return next()
    for (let i = 0; i < steps.length; i++) {
      const why = blocker(steps[i]!)
      if (why) {
        go(i)
        return setFormError(why)
      }
    }
    adding.current = true
    add.mutate({
      body: mode === 'multi'
        ? importRequest(rows, options, scanSchedule)
        : { name: name.trim(), kind, root_path: folder, scan_schedule: scanSchedule },
      choices: { scan: scanAfter, metadata, segments },
    })
  }

  /** moss's timer scans a library on an interval at once when it was never scanned, whatever the box says. */
  const firstScanSoon = !scanAfter && durationSeconds(scanSchedule) !== null

  const rowEdit = (path: string, change: RowEdit) => setEdits((m) => ({ ...m, [path]: { ...m[path], ...change } }))
  const option = (change: Partial<ImportOptions>) => setOptions((o) => ({ ...o, ...change }))
  const setAll = (pick: (r: (typeof rows)[number]) => boolean) =>
    setEdits((m) => {
      const next = { ...m }
      for (const r of rows) next[r.candidate.root_path] = { ...next[r.candidate.root_path], selected: pick(r) }
      return next
    })

  const summary: Record<StepId, string | undefined> = {
    folder: folder || undefined,
    details: name.trim() ? `${name.trim()} · ${kindWord(kind)}` : undefined,
    libraries: rows.length ? `${chosen.length} of ${rows.length} folders` : undefined,
    options: describeSchedule(scanSchedule),
  }

  if (outcome) {
    const count = (s: string) => outcome.results.filter((r) => r.status === s).length
    const scans = outcome.setUp.filter((s) => s.scanning).length
    return (
      <Preview title="Add Libraries" className="lib-preview list-page" onClose={onClose}
        footer={<button ref={focusOnShow} className="btn primary" type="button" onClick={onClose}>Done</button>}>
        <div className="wiz-result" role="alert">
          <h3>
            {count('created') === 0 ? 'No Libraries Added' : `Added ${count('created')} ${count('created') === 1 ? 'Library' : 'Libraries'}`}
          </h3>
          <p className="drawer-note">
            {count('exists') > 0 && `${count('exists')} already existed. `}
            {count('failed') > 0 && `${count('failed')} could not be added. `}
            {scans > 0 && (scans === count('created') ? 'Scans were started for the new libraries.' : `${scans} of the new libraries ${scans === 1 ? 'is' : 'are'} being scanned.`)}
          </p>
          <ul className="failed-list">
            {problemsOf(outcome).map((p) => (
              <li key={p.path} className="well">
                <span>{p.name}</span>
                <span className="m">{p.text}</span>
              </li>
            ))}
          </ul>
        </div>
      </Preview>
    )
  }

  const footer = (
    <>
      {error && <FormNotice tone="negative">{error}</FormNotice>}
      {/* The button shows this; a screen reader is not told that a button's text changed. */}
      <p className="sr-only" role="status">{pending ? 'Adding…' : ''}</p>
      {idx > 0 && <button className="btn drawer-foot-start" type="button" disabled={looking || pending} onClick={() => go(idx - 1)}>Back</button>}
      <DrawerCancel disabled={looking || pending} />
      {/* Separate keys: one shared button node would flip from type=button to type=submit during the very click
          that reaches the last stage, and the browser would then submit that click, adding the libraries before
          the Options stage is seen. */}
      {last ? (
        <button key="add" className="btn primary" type="submit" form={formId} disabled={pending}>
          {pending ? 'Adding…' : mode === 'multi' ? `Add ${chosen.length} ${chosen.length === 1 ? 'Library' : 'Libraries'}` : 'Add Library'}
        </button>
      ) : (
        <button key="next" className="btn primary" type="button" disabled={looking} onClick={next}>
          Next
        </button>
      )}
    </>
  )

  return (
    <Preview title="Add Library" className="lib-preview list-page" onClose={onClose} footer={footer} unsaved={(reached > 0 || folder !== (firstFolder ?? '')) && !pending}>
      <div className="wiz">
        <nav className="wiz-steps" aria-label="Steps">
          <ol>
            {steps.map((id, i) => (
              <li key={id} data-state={i === idx ? 'current' : i < idx ? 'done' : 'todo'}>
                <button
                  type="button"
                  className="wiz-step"
                  aria-current={i === idx ? 'step' : undefined}
                  disabled={i > reached || looking || pending}
                  onClick={() => {
                    if (i > idx) {
                      const why = blocker(step)
                      if (why) return setFormError(why)
                      // The folder may be another one now, so the next stage must be filled in for it.
                      if (step === 'folder') return void lookInside()
                    }
                    go(i)
                  }}
                >
                  <span className="wiz-num" aria-hidden="true">{i < idx ? '✓' : i + 1}</span>
                  <span className="wiz-step-text">
                    <span className="wiz-step-label">{LABELS[id]}</span>
                    {summary[id] && i < idx && <span className="wiz-step-sum">{summary[id]}</span>}
                  </span>
                </button>
              </li>
            ))}
          </ol>
        </nav>

        <form id={formId} data-step={step} className={`wiz-body edit-form${step === 'libraries' ? ' wide' : ''}`} onSubmit={submit} aria-label="Add Library">
          <div className="wiz-main">
            {step === 'folder' && (
              <>
                <header className="wiz-head">
                  <h3>Where is it?</h3>
                  <p>Open folders until you are in the one that holds your media. Kownip looks inside it for you: a folder of movies, a folder of series, or a folder holding several libraries.</p>
                </header>
                <p className="folder-peek" role="status" aria-live="polite">
                  {checking
                    ? <><Spinner />Looking inside this folder…</>
                    : !peeked
                    ? null
                    : peeked.existing_library
                      ? `Already the library “${peeked.existing_library.name}”.`
                      : peeked.shape === 'collection'
                        ? <>A folder of {peeked.items.length} libraries detected. You can add them all at once by hitting <em>Next</em>.</>
                        : peekKindLine(peeked)}
                </p>
                {/* Wait for the settings, so the picker opens at the media folder and does not jump there later. */}
                {settings.isPending ? null : <FolderPicker onChange={pickFolder} start={mediaDir} />}
              </>
            )}

            {step === 'details' && (
              <>
                <header className="wiz-head">
                  <h3>What do you want to call it?</h3>
                  <p>
                    {detected?.kind
                      ? `We looked inside and ${detectedLine(detected)} ${sentence(detected.reason)} Change anything that is not right.`
                      : 'We found no video files in there yet, so pick the type yourself.'}
                  </p>
                </header>
                {detected?.shape === 'collection' && (
                  <div className="wiz-banner" role="status">
                    <span>This Folder Holds {detected.items.length} folders that look like libraries of their own.</span>
                    <button className="btn" type="button" onClick={() => { setMode('multi'); edit() }}>Add Them Separately</button>
                  </div>
                )}
                {kind === 'shows' && detected?.shape === 'library' && detected.kind === 'movies' && (
                  <div className="wiz-banner" role="status">
                    <span>
                      Kownip found no episode numbers in these files (S01E02, 1x02, Episode 4). A Series library leaves out
                      every file that is not an episode.
                    </span>
                    <button className="btn" type="button" onClick={() => { setKind('movies'); edit() }}>Use Movies</button>
                  </div>
                )}
                <label className="wiz-field">
                  <span>Name</span>
                  <input
                    value={name}
                    onChange={(e) => { setName(e.target.value); edit() }}
                    maxLength={200}
                    autoComplete="off"
                    placeholder="Movies"
                    data-autofocus
                  />
                </label>
                <fieldset className="wiz-kinds">
                  <legend>What is in it?</legend>
                  <div className="wiz-kind-grid">
                    {KINDS.map((k) => (
                      <label key={k.value} className="wiz-kind">
                        <input
                          type="radio"
                          name={kindName}
                          value={k.value}
                          checked={kind === k.value}
                          onChange={() => { setKind(k.value); edit() }}
                        />
                        <strong>{k.label}</strong>
                        <span className="field-hint">{k.hint}</span>
                      </label>
                    ))}
                  </div>
                </fieldset>
              </>
            )}

            {step === 'libraries' && (
              <div className="lib-cols">
                <aside className="lib-side">
                  <header className="wiz-head">
                    <h3>This Folder Holds {rows.length} libraries</h3>
                    <p>Each folder inside it can become a library named after the folder. We guessed the type of each one. Tap a folder to leave it out.</p>
                  </header>
                  <p className="lib-count" role="status">{chosen.length} of {rows.length} selected</p>
                  <label className="lib-all" data-material="control" data-on={pickable.some((r) => r.selected) ? '' : undefined} data-disabled={pickable.length === 0 ? '' : undefined}>
                    <input
                      type="checkbox"
                      className="sr-only"
                      aria-label="Select All"
                      ref={(el) => { if (el) el.indeterminate = pickable.some((r) => r.selected) && !pickable.every((r) => r.selected) }}
                      checked={pickable.length > 0 && pickable.every((r) => r.selected)}
                      disabled={pickable.length === 0}
                      onChange={(e) => { const on = e.target.checked; setAll((r) => on && !r.candidate.existing_library); edit() }}
                    />
                    Select All
                  </label>
                  {mixed ? (
                    <p className="drawer-note" role="status">This folder holds both movies and series, so each folder has to be its own library.</p>
                  ) : (
                    <div className="wiz-banner">
                      <span>Rather have everything in this folder as one library?</span>
                      <button className="btn" data-material="control" type="button" onClick={() => { setMode('single'); edit() }}>Add As One Library</button>
                    </div>
                  )}
                </aside>
                <div className="lib-main">
                <div className="lib-table" role="table" aria-label="Folders">
                  <div className="lib-head" role="row">
                    <span role="columnheader">Folder</span>
                    <span role="columnheader">Library Name</span>
                    <span role="columnheader">Type</span>
                  </div>
                    {rows.map((r) => {
                      const c = r.candidate
                      const path = c.root_path
                      const renamed = r.selected && finalName(r, options) !== c.name
                      return (
                        // Clicking the empty part of a row ticks its box; the box, name and type still work on their own.
                        // eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/interactive-supports-focus -- the keyboard and screen readers use the checkbox inside the row
                        <div
                          key={path}
                          role="row"
                          className="lib-row"
                          data-material="tile"
                          data-off={r.selected ? undefined : ''}
                          data-selected={r.selected ? '' : undefined}
                          data-pickable={c.existing_library ? undefined : ''}
                          data-press={c.existing_library ? undefined : ''}
                          // The type rail picks the row when pressed (never drops it). The name field only edits; typing in it picks the row too.
                          onPointerDown={(e) => {
                            const t = e.target as HTMLElement
                            if (c.existing_library || r.selected || !t.closest('[role="radiogroup"]')) return
                            rowEdit(path, { selected: true })
                            edit()
                          }}
                          onClick={(e) => {
                            if (c.existing_library || (e.target as HTMLElement).closest('input, button, [role="radiogroup"]')) return
                            rowEdit(path, { selected: !r.selected })
                            edit()
                          }}
                        >
                          <div role="cell">
                            <input
                              type="checkbox"
                              className="sr-only"
                              checked={r.selected}
                              disabled={!!c.existing_library}
                              aria-label={`Add ${c.name}`}
                              onChange={(e) => { rowEdit(path, { selected: e.target.checked }); edit() }}
                            />
                            <span className="lib-path" title={path}>{path}</span>
                            <p className="lib-found" title={c.existing_library ? undefined : c.note ?? c.reason}>
                            {c.existing_library
                              ? `Already the library “${c.existing_library.name}”.`
                              : foundText(c)}
                            {renamed ? ` Will be named "${finalName(r, options)}".` : ''}
                            </p>
                          </div>
                          <div role="cell">
                            <input
                              value={r.name}
                              disabled={!!c.existing_library}
                              aria-label={`Name for ${c.name}`}
                              maxLength={200}
                              onChange={(e) => rowEdit(path, { name: e.target.value, selected: true })}
                            />
                          </div>
                          <div role="cell">
                            <Segmented
                              label={`Kind for ${c.name}`}
                              options={['Movies', 'Series']}
                              value={r.kind === 'shows' ? 'Series' : 'Movies'}
                              disabled={!!c.existing_library}
                              onChange={(v) => rowEdit(path, { kind: v === 'Series' ? 'shows' : 'movies', selected: true })}
                            />
                          </div>
                        </div>
                      )
                    })}
                </div>
                </div>
              </div>
            )}

            {step === 'options' && (
              <>
                <header className="wiz-head">
                  <h3>Last Details</h3>
                  <p>The defaults suit most libraries. You can change these later.</p>
                </header>
                <div className="wiz-tabs" role="tablist" aria-label="Option Level">
                  <button type="button" role="tab" aria-selected={!advanced} className="wiz-tab" onClick={() => setAdvanced(false)}>Basic</button>
                  <button type="button" role="tab" aria-selected={advanced} className="wiz-tab" onClick={() => setAdvanced(true)}>Advanced</button>
                </div>
                {!advanced ? (
                  <>
                    <div className="wiz-field">
                      <span>Scan Schedule</span>
                      <ScheduleInput
                        label="Scan Schedule"
                        allowManual
                        value={scanSchedule}
                        onChange={(text, valid) => { setScanSchedule(text); setScheduleOk(valid); edit() }}
                      />
                      <span className="field-hint">How often Kownip looks for new files. Manual means only when you start a scan.</span>
                    </div>
                    <div className="wiz-checks">
                      <Checkbox
                        label={mode === 'multi' ? 'Scan Each New Library Right Away' : 'Scan It Right Away'}
                        checked={scanAfter}
                        onChange={(e) => setScanAfter(e.target.checked)}
                        aria-describedby={firstScanSoon ? soonId : undefined}
                      />
                      {firstScanSoon && (
                        <span className="field-hint" id={soonId}>This schedule still starts the first scan within a minute. Choose “Manual Only” to start it yourself.</span>
                      )}
                      <Checkbox label="Look Up Metadata for New Titles" checked={metadata} onChange={(e) => setMetadata(e.target.checked)} />
                      <Checkbox
                        label="Detect Intros and Outros"
                        checked={segments}
                        onChange={(e) => setSegments(e.target.checked)}
                        aria-describedby={detectId}
                      />
                      <span className="field-hint" id={detectId}>Kownip reads the video to find what a viewer can skip. Movies need a credits model for it.</span>
                    </div>
                  </>
                ) : (
                  <>
                    {mode === 'multi' && (
                      <div className="lib-pair">
                        <label className="wiz-field">
                          <span>Name Prefix</span>
                          <input value={options.prefix} onChange={(e) => option({ prefix: e.target.value })} autoComplete="off" />
                        </label>
                        <label className="wiz-field">
                          <span>Name Suffix</span>
                          <input value={options.suffix} onChange={(e) => option({ suffix: e.target.value })} autoComplete="off" />
                        </label>
                      </div>
                    )}
                    <p className="drawer-note">More settings arrive when Kownip has them.</p>
                    <Checkbox disabled label="Ignore Hidden Folders and Sample Files" />
                    <label className="wiz-field">
                      <span>Ignore Patterns</span>
                      <input disabled placeholder="*.sample.*, extras/" />
                    </label>
                  </>
                )}
              </>
            )}
          </div>
        </form>
      </div>
    </Preview>
  )
}
