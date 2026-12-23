import { useState, type ReactNode } from 'react'
import { Checkbox, Drawer, Select, SkeletonBar, TextInput, describeError, DrawerCancel } from '@kow/shared'
import { ExportText, ImportText } from './FileText'
import { FormNotice } from './ModalForm'
import type { CustomFormatInput } from '../api/queries/formats'
import {
  useImportRules, useReadRuleFile, useRuleFile,
  type RuleFileApp, type RuleFileFormat, type RuleFileKind, type RuleFileNote, type RuleFileReading,
} from '../api/queries/ruleFiles'
import {
  EXAMPLES, WORDS, fileName, formatChoices, formatToAdd, importBody, isPlain, plural, qualityChanges, refusalText, saveLabel, singleFormat, startChoices, storedText, undecided,
  type Choices,
} from '../pages/ruleFileModel'
import './ListPage.css'
import './RuleTransfer.css'

const MAX_FILE_BYTES = 1_000_000
const APPS: { value: RuleFileApp; label: string }[] = [{ value: 'sonarr', label: 'Sonarr' }, { value: 'radarr', label: 'Radarr' }]

/** What an export holds: every item of `kind`, or the ones with `ids`. `name` says what it is, for the title and the file. */
export interface RuleExport { kind: RuleFileKind; name: string; ids?: string[] }

/** Custom formats, quality profiles or quality definitions as text to copy or save, for another kownip or to keep. */
export function ExportDialog({ kind, name, ids, onClose, onCopied }: RuleExport & { onClose: () => void; onCopied: (message: string) => void }) {
  const file = useRuleFile(kind, ids)
  return (
    <ExportText
      title={`Export ${name}`}
      name={name}
      fileName={fileName(name)}
      text={file.data && JSON.stringify(file.data, null, 2)}
      note={kind === 'quality-profiles'
        ? 'Import this in any kownip server to add it there. The custom formats with a score come with it.'
        : 'Import this in any kownip server to use it there.'}
      waiting={file.isError
        ? <p className="form-error" role="alert">{describeError(file.error, '').message}</p>
        : <div role="status" aria-label="Loading"><SkeletonBar width="90%" /></div>}
      onClose={onClose}
      onCopied={onCopied}
    />
  )
}

interface ImportDialogProps {
  kind: RuleFileKind
  onClose: () => void
  /** The import is stored. */
  onSaved: (message: string) => void
  /** One custom format goes to its editor, which saves it. */
  onFormat?: (format: CustomFormatInput) => void
}

/** Reads a file (of kownip, Sonarr, Radarr or the TRaSH Guides) and shows what it holds and what is left out. Nothing
    is stored before Save. */
export function ImportDialog({ kind, onClose, onSaved, onFormat }: ImportDialogProps) {
  const read = useReadRuleFile()
  const save = useImportRules()
  const [text, setText] = useState('')
  const [error, setError] = useState<string>()
  /** The text can be from either app, and it makes a difference. */
  const [askApp, setAskApp] = useState(false)
  const [review, setReview] = useState<{ reading: RuleFileReading; choices: Choices }>()

  const changeText = (next: string) => { setText(next); setError(undefined); setAskApp(false) }

  const run = (from: string, app?: RuleFileApp) => {
    setError(undefined)
    read.mutate({ kind, text: from, ...(app ? { app } : {}) }, {
      onSuccess: (reading) => {
        if (reading.needs_app) return setAskApp(true)
        const single = onFormat && singleFormat(reading)
        const format = single && isPlain(single) && formatToAdd(single)
        if (format) return onFormat(format)
        setReview({ reading, choices: startChoices(reading) })
      },
      onError: (err) => setError(refusalText(err)),
    })
  }

  if (review) {
    const { reading, choices } = review
    const single = onFormat && singleFormat(reading)
    const body = importBody(reading, choices)
    const nothing = body.formats.length + body.profiles.length + body.qualities.length === 0
    const open = undecided(reading, choices)
    const unnamed = body.profiles.some((p) => !p.name)
    const store = () => {
      setError(undefined)
      save.mutate(body, { onSuccess: (stored) => onSaved(storedText(stored)), onError: (err) => setError(refusalText(err)) })
    }
    const back = () => { setReview(undefined); setError(undefined) }
    return (
      <Drawer
        title={`Import ${WORDS[kind].many}`}
        onClose={onClose}
        unsaved={!save.isPending}
        variant="modal"
        className="rule-transfer"
        back={{ label: 'Back to the file', onBack: back, asks: JSON.stringify(choices) !== JSON.stringify(startChoices(reading)) }}
        footer={
          <>
            {error && <FormNotice tone="negative">{error}</FormNotice>}
            <DrawerCancel />
            {single
              ? <button className="btn primary" type="button" onClick={() => { const format = formatToAdd(single); if (format) onFormat?.(format) }}>Open in the editor</button>
              : !nothing && (
                <button className="btn primary" type="button" disabled={save.isPending || open.length > 0 || unnamed} onClick={store}>
                  {save.isPending ? 'Saving…' : saveLabel(body)}
                </button>
              )}
          </>
        }
      >
        <Review reading={reading} choices={choices} single={single} nothing={nothing && !single && open.length === 0}
          onChange={(next) => { setReview({ reading, choices: next }); setError(undefined) }} />
      </Drawer>
    )
  }

  return (
    <ImportText
      title={`Import ${WORDS[kind].many}`}
      note="Paste an export from kownip, Sonarr or Radarr, or the JSON of the TRaSH Guides. You see what it holds before anything is saved."
      example={EXAMPLES[kind]}
      text={text}
      maxBytes={MAX_FILE_BYTES}
      tooLarge="This file is too large. Import it in smaller parts."
      error={error}
      reading={read.isPending}
      blocked={askApp}
      onText={changeText}
      onError={setError}
      onRead={run}
      onClose={onClose}
    >
      {askApp && (
        <div className="rule-app" role="group" aria-label="Which app is this from?">
          <p>Which app is this from? Sonarr and Radarr mean different things by the same numbers in it.</p>
          {APPS.map((app) => <button key={app.value} className="btn" type="button" disabled={read.isPending} onClick={() => run(text, app.value)}>{app.label}</button>)}
        </div>
      )}
    </ImportText>
  )
}

/** What the file holds, what was changed or left out, and the choices. */
function Review({ reading, choices, single, nothing, onChange }: {
  reading: RuleFileReading
  choices: Choices
  single?: RuleFileFormat
  /** There is nothing to store. */
  nothing: boolean
  onChange: (choices: Choices) => void
}) {
  const { kind } = reading
  const changed = reading.qualities.filter((q) => q.changed)
  const app = APPS.find((a) => a.value === reading.app)?.label
  const open = undecided(reading, choices)
  const setProfile = (index: number, patch: Partial<Choices['profiles'][number]>) =>
    onChange({ ...choices, profiles: choices.profiles.map((p, i) => (i === index ? { ...p, ...patch } : p)) })
  return (
    <div className="rule-review">
      <p className="drawer-note" role="status">
        {app && `This file is from ${app}. `}
        {nothing
          ? kind === 'quality-definitions' ? 'It has the same values as this server. There is nothing to change.' : 'There is nothing in it to add.'
          : kind === 'quality-definitions'
            ? `${plural(changed.length, kind)} will change. Sizes are in MB per minute.`
            : open.length > 0 && !single ? 'Choose what happens with the marked formats. Nothing is saved yet.' : 'Nothing is saved yet.'}
      </p>
      {reading.notes.length > 0 && <Notes notes={reading.notes} />}

      {reading.profiles.length > 0 && (
        <section aria-label="Quality profiles">
          <h3>Profiles</h3>
          <ul className="rule-items">
            {reading.profiles.map((draft, i) => {
              const choice = choices.profiles[i]!
              return (
                <li key={i} className="rule-item" data-left-out={draft.profile ? undefined : ''}>
                  <div className="rule-item-head">
                    {draft.profile ? (
                      <>
                        {reading.profiles.length > 1 && <Checkbox label={`Add ${draft.name}`} checked={choice.add} onChange={(e) => setProfile(i, { add: e.target.checked })} />}
                        <TextInput aria-label={`Name for ${draft.name}`} value={choice.name} maxLength={100} autoComplete="off" disabled={!choice.add}
                          aria-invalid={choice.add && !choice.name.trim() ? true : undefined} onChange={(e) => setProfile(i, { name: e.target.value })} />
                      </>
                    ) : (
                      <>
                        <span className="rule-item-name">{draft.name || 'Profile with no name'}</span>
                        <span className="rule-item-state">Left out</span>
                      </>
                    )}
                  </div>
                  {draft.notes.length > 0 && <Notes notes={draft.notes} />}
                </li>
              )
            })}
          </ul>
        </section>
      )}

      {reading.formats.length > 0 && (
        <section aria-label="Custom formats">
          {kind === 'quality-profiles' && <h3>Custom formats they score</h3>}
          <ul className="rule-items">
            {reading.formats.map((format) => (
              <FormatItem key={format.ref} format={format}
                state={stateText(format, choices.formats[format.ref], !!single)}
                control={!single && <FormatPick kind={kind} format={format} choices={choices} onChange={onChange} />} />
            ))}
          </ul>
        </section>
      )}

      {changed.length > 0 && (
        <ul className="rule-items" aria-label="Changes">
          {changed.map((q) => (
            <li key={q.quality} className="rule-item">
              <span className="rule-item-name">{q.name}</span>
              <dl className="rule-changes">
                {qualityChanges(q).map((change) => <Change key={change.label} {...change} />)}
              </dl>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** A value that changes, in a `rule-changes` list. */
export function Change({ label, from, to }: { label: string; from: string; to: string }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd><del>{from}</del> <span aria-hidden="true">→</span><span className="sr"> becomes </span> <ins>{to}</ins></dd>
    </div>
  )
}

/** How a format of the file stands, beside its name. A format with a choice says it in the choice. */
export function stateText(format: RuleFileFormat, choice: string | undefined, single: boolean): string | undefined {
  if (format.state === 'left_out') return 'Left out'
  if (format.state === 'same') return 'Already here'
  if (format.state === 'changed') return 'Already here, changed. Yours is used'
  if (format.state === 'older') return 'Already here, an older version. Yours is used'
  if (format.state === 'clash') return single ? `Its name is taken here. It opens as “${format.free_name}”.` : 'Another format here has this name'
  return choice === undefined && !single ? 'Choose' : undefined
}

/** `score`: what the profile gives for it, at the end of its line. */
export function FormatItem({ format, state, score, control }: { format: RuleFileFormat; state?: string; score?: number; control: ReactNode }) {
  return (
    <li className="rule-item" data-left-out={format.state === 'left_out' || undefined}>
      <div className="rule-item-head">
        <span>
          <span className="rule-item-name">{format.name || 'Format with no name'}</span>
          {state && <span className="rule-item-state"> · {state}</span>}
        </span>
        {score === undefined ? control : <span className="rule-score">{score.toLocaleString('en-GB')}</span>}
      </div>
      {score !== undefined && control}
      {format.notes.length > 0 && <Notes notes={format.notes} />}
      {format.needs_choice && (
        <ul className="rule-notes" aria-label={`Conditions of ${format.name} in the app`}>
          {format.source.map((line, i) => <li key={i}>In the app: {line}</li>)}
        </ul>
      )}
    </li>
  )
}

export function FormatPick({ kind, format, choices, onChange }: { kind: RuleFileKind; format: RuleFileFormat; choices: Choices; onChange: (choices: Choices) => void }) {
  const options = formatChoices(kind, format)
  if (options.length === 0) return null
  const choice = choices.formats[format.ref]
  return (
    <Select
      name={`What to do with ${format.name}`}
      hideName
      value={options.find((o) => o.value === choice)?.label ?? 'Choose'}
      items={options.map((o) => ({ label: o.label, checked: o.value === choice, onSelect: () => onChange({ ...choices, formats: { ...choices.formats, [format.ref]: o.value } }) }))}
    />
  )
}

export function Notes({ notes }: { notes: RuleFileNote[] }) {
  return (
    <ul className="rule-notes" aria-label="What changed">
      {notes.map((note, i) => (
        <li key={i}>{note.condition && <><strong>{note.condition}</strong>: </>}{note.text}</li>
      ))}
    </ul>
  )
}
