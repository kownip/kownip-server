import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { AddIcon, CloneIcon, ConfirmDialog, Drawer, Select, TextInput, DrawerCancel, useChanged } from '@kow/shared'
import { FormRow } from './FormRow'
import { FormGroup, FormNotice, ToggleList, ToggleRow } from './ModalForm'
import { ImportDialog } from './RuleTransfer'
import { AddCard, SettingsCard } from './SettingsCard'
import { type CustomFormat, type CustomFormatInput, type CustomFormatTest, useDeleteCustomFormat, useSaveCustomFormat, useTestRelease } from '../api/queries/formats'
import {
  MAX_CONDITIONS, MAX_CONDITION_NAME, TYPES, choicesOf, cloneCondition, cloneFormat, conditionTitle, conditionValue, describe, fromFormat, newCondition, newDraft, problemWith,
  refusalFor, removeCondition, ruleText, setType, toInput, typeInfo, updateCondition,
  type Draft, type DraftCondition, type Problem,
} from '../pages/formatModel'
import { RELEASE_LANGUAGES, type ReleaseLanguage } from '../pages/releaseLanguages'
import './ListPage.css'
import './ProfileModal.css'
import './FormatModal.css'

interface FormatModalProps {
  /** The format being edited; omit to add one. */
  format?: CustomFormat
  /** A format to start from: the new format begins as its copy. */
  clone?: CustomFormat
  /** A format read from a file: the new format begins as it is. */
  start?: CustomFormatInput
  onClose: () => void
  onSaved: (message: string) => void
}

/** Add or edit a custom format in a wide dialog: a name and conditions on a release at the left. At the right, a
    release name can be tried against the unsaved format. */
export function FormatModal({ format, clone, start, onClose, onSaved }: FormatModalProps) {
  const save = useSaveCustomFormat()
  const remove = useDeleteCustomFormat()
  const nameId = useId()
  const formId = useId()
  const [draft, setDraft] = useState<Draft>(() => (format ? fromFormat(format) : clone ? cloneFormat(clone) : start ? fromFormat(start) : newDraft()))
  const [problem, setProblem] = useState<Problem>()
  const [deleting, setDeleting] = useState(false)
  const [importing, setImporting] = useState(false)
  /** The condition view, shown in the dialog in place of the format: choosing a type for a new condition, or editing
      one (`index` is undefined for a new one). */
  const [step, setStep] = useState<{ kind: 'pick' } | { kind: 'edit'; index?: number; condition: DraftCondition }>()
  /** The condition view holds changes that are not in the format yet. */
  const [conditionChanged, setConditionChanged] = useState(false)
  const body = useRef<HTMLDivElement>(null)
  /** The control that opened the condition view. Focus goes back to it when the view closes. */
  const opener = useRef<HTMLElement | null>(null)

  const openStep = (next: NonNullable<typeof step>) => {
    if (!step) opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    setStep(next)
  }
  const closeStep = () => setStep(undefined)

  // What came from a file is nowhere else yet, so it counts as changed from the start.
  const changed = useChanged(toInput(draft)) || !!start
  const change = (next: Draft) => { setDraft(next); setProblem(undefined) }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const found = problemWith(draft)
    if (found) return setProblem(found)
    setProblem(undefined)
    save.mutate(
      { id: format?.id, format: toInput(draft) },
      {
        onSuccess: (saved) => onSaved(`${format ? 'Saved' : 'Added'} ${saved.name}.`),
        onError: (error) => setProblem(refusalFor(error)),
      },
    )
  }

  const confirmDelete = () => {
    if (!format) return
    remove.mutate(format.id, {
      onSuccess: () => onSaved(`Deleted ${format.name}.`),
      onError: (error) => { setDeleting(false); setProblem(refusalFor(error)) },
    })
  }

  const title = format ? `Edit ${format.name}` : 'Add custom format'
  const nameProblem = problem?.field === 'name' ? problem.text : undefined
  const listProblem = problem?.field === 'conditions'
    ? problem.index === undefined ? problem.text : `Condition ${problem.index + 1}: ${problem.text}`
    : undefined
  const formProblem = problem && !problem.field ? problem.text : undefined

  const footer = (
    <>
      {formProblem && <FormNotice tone="negative">{formProblem}</FormNotice>}
      {!format && (
        <button className="btn drawer-foot-start" type="button" onClick={() => setImporting(true)}>Import</button>
      )}
      {format && (
        <button className="btn danger drawer-foot-start" type="button" aria-label={`Delete ${format.name}`} onClick={() => setDeleting(true)}>
          Delete
        </button>
      )}
      <DrawerCancel />
      <button className="btn primary" type="submit" form={formId} disabled={save.isPending}>
        {save.isPending ? 'Saving…' : format ? 'Save' : 'Add format'}
      </button>
    </>
  )

  // A new view starts at its top, with focus on its first field. Back on the format, focus returns to the opener.
  const stepKey = step?.kind === 'edit' ? `edit-${step.condition.key}` : step?.kind
  useEffect(() => {
    const el = body.current
    if (!el) return
    if (stepKey) {
      el.scrollTop = 0
      const view = el.querySelector('.format-view')
      ;(view?.querySelector<HTMLElement>('[data-autofocus]') ?? view?.querySelector<HTMLElement>('button'))?.focus()
    } else if (opener.current) {
      const back = opener.current.isConnected ? opener.current : el.querySelector<HTMLElement>('.format-conditions button')
      back?.focus()
      opener.current = null
    }
  }, [stepKey])

  let view: { title: string; footer?: ReactNode; content: ReactNode } | undefined
  if (step?.kind === 'pick') {
    view = {
      title: 'Add condition',
      content: <TypePicker onPick={(type) => setStep({ kind: 'edit', condition: newCondition(type) })} />,
    }
  } else if (step?.kind === 'edit') {
    const index = step.index
    const info = typeInfo(step.condition.type)
    const conditionFormId = `${formId}-condition`
    view = {
      title: index === undefined ? `Add ${info.label.toLowerCase()} condition` : `Edit ${info.label.toLowerCase()} condition`,
      footer: (
        <>
          {index !== undefined && (
            <button className="btn danger drawer-foot-start" type="button" onClick={() => { change(removeCondition(draft, index)); closeStep() }}>Delete</button>
          )}
          <DrawerCancel />
          <button className="btn primary" type="submit" form={conditionFormId}>{index === undefined ? 'Add' : 'Save'}</button>
        </>
      ),
      content: (
        <ConditionEditor
          key={step.condition.key}
          formId={conditionFormId}
          initial={step.condition}
          onChanged={setConditionChanged}
          onType={(type) => setStep({ ...step, condition: { ...step.condition, type } })}
          onSave={(condition) => {
            const conditions = [...draft.conditions]
            if (index === undefined) conditions.push(condition)
            else conditions[index] = condition
            change({ ...draft, conditions })
            closeStep()
          }}
        />
      ),
    }
  }

  return (
    <Drawer
      title={view?.title ?? title}
      onClose={view ? closeStep : onClose}
      unsaved={view ? conditionChanged : changed && !save.isPending && !remove.isPending}
      back={view ? { label: 'Back to the format', onBack: closeStep, asks: true } : undefined}
      variant="modal"
      footer={view ? view.footer : footer}
      bodyRef={body}
    >
      {view && <div className="format-view">{view.content}</div>}
      {/* The format stays mounted under a condition view, so "Try a release" keeps its text. */}
      <div className="acq-cols format-cols" hidden={!!view}>
        <form id={formId} className="edit-form acq-form mform format-form" onSubmit={submit} aria-label={title}>
          <div className="acq-col">
            <FormGroup title="General" columns={1}>
              <FormRow stacked label="Name" htmlFor={nameId} error={nameProblem}>
                <TextInput
                  id={nameId}
                  value={draft.name}
                  onChange={(e) => change({ ...draft, name: e.target.value })}
                  maxLength={100}
                  autoComplete="off"
                  aria-invalid={nameProblem ? true : undefined}
                  data-autofocus={format ? undefined : ''}
                />
              </FormRow>
              <ToggleList>
                <ToggleRow
                  label="Include custom format when renaming"
                  hint="The format's name can then go in a file name."
                  checked={draft.includeInName ?? false}
                  onChange={(on) => change({ ...draft, includeInName: on })}
                />
              </ToggleList>
            </FormGroup>

            <FormGroup title="Conditions" columns={1} lead={ruleText(draft)} error={listProblem}>
              <ul className="format-conditions" aria-label="Conditions">
                {draft.conditions.map((condition, index) => {
                  const label = `Condition ${index + 1}`
                  return (
                    <SettingsCard
                      key={condition.key}
                      name={conditionTitle(condition)}
                      openLabel={`Edit ${label}`}
                      onOpen={() => openStep({ kind: 'edit', index, condition })}
                      actions={[{ label: `Clone ${label}`, icon: <CloneIcon />, onPress: () => change(cloneCondition(draft, index)) }]}
                    >
                      <span className="card-chips" title={describe(condition)}>
                        <span className="card-chip"><span className="card-chip-text">{typeInfo(condition.type).label}</span></span>
                        {condition.name.trim() && conditionValue(condition) && <span className="card-chip"><span className="card-chip-text">{conditionValue(condition)}</span></span>}
                        {condition.negate && <span className="card-chip" data-kind="negate"><span className="card-chip-text">Negated</span></span>}
                        {condition.required && <span className="card-chip" data-kind="required"><span className="card-chip-text">Required</span></span>}
                      </span>
                    </SettingsCard>
                  )
                })}
                {draft.conditions.length < MAX_CONDITIONS && <AddCard label="Add condition" icon={<AddIcon />} onPress={() => openStep({ kind: 'pick' })} />}
              </ul>
            </FormGroup>
          </div>
        </form>

        <TryRelease draft={draft} />
      </div>

      {importing && (
        <ImportDialog
          kind="custom-formats"
          onClose={() => setImporting(false)}
          onSaved={onSaved}
          onFormat={(imported) => { setImporting(false); change(fromFormat(imported)) }}
        />
      )}

      {format && deleting && (
        <ConfirmDialog
          tone="danger"
          title={`Delete ${format.name}?`}
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onConfirm={confirmDelete}
          onCancel={() => setDeleting(false)}
        >
          <p>The format {format.name} is removed, with its score in every profile. This cannot be undone.</p>
        </ConfirmDialog>
      )}
    </Drawer>
  )
}

/** The list of condition types; picking one starts a new condition of that type. */
function TypePicker({ onPick }: { onPick: (type: DraftCondition['type']) => void }) {
  return (
    <>
      <p className="drawer-note">What should the condition look at?</p>
      <ul className="format-types" aria-label="Condition types">
        {TYPES.map((t) => (
          <li key={t.type}>
            <button type="button" className="format-type" onClick={() => onPick(t.type)}>{t.label}</button>
          </li>
        ))}
      </ul>
    </>
  )
}

interface ConditionEditorProps {
  /** The form's id: the dialog's footer holds its submit button. */
  formId: string
  initial: DraftCondition
  /** Told whether the form differs from `initial`, so that the dialog asks before it drops the change. */
  onChanged: (changed: boolean) => void
  /** Called when the type changes, so the dialog's title can name it. */
  onType: (type: DraftCondition['type']) => void
  onSave: (condition: DraftCondition) => void
}

/** One condition, as a view in the format dialog: its type, its value (the entry depends on the type), and the two
    switches. It changes the format only on Save. */
function ConditionEditor({ formId, initial, onChanged, onType, onSave }: ConditionEditorProps) {
  const [condition, setCondition] = useState(initial)
  const changed = useChanged(condition)
  useEffect(() => {
    onChanged(changed)
    return () => onChanged(false)
  }, [changed, onChanged])
  const [problem, setProblem] = useState<string>()
  const info = typeInfo(condition.type)
  const id = useId()
  const holder = (c: DraftCondition): Draft => ({ name: 'x', conditions: [c] })
  const patch = (next: Partial<Omit<DraftCondition, 'key' | 'type'>>) => { setCondition(updateCondition(holder(condition), 0, next).conditions[0]!); setProblem(undefined) }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const found = problemWith(holder(condition))
    if (found) return setProblem(found.text)
    onSave(condition)
  }

  const bound = (name: 'min' | 'max', text: string) => (
    <div className="format-bound">
      <label htmlFor={`${id}-${name}`}>{text}</label>
      <TextInput
        id={`${id}-${name}`}
        inputMode="decimal"
        autoComplete="off"
        value={condition[name]}
        aria-invalid={problem ? true : undefined}
        data-autofocus={name === 'min' ? '' : undefined}
        onChange={(e) => patch({ [name]: e.target.value })}
      />
      {info.unit && <span className="format-unit">{info.unit}</span>}
    </div>
  )

  return (
    <form id={formId} className="edit-form acq-form mform format-condition-form" onSubmit={submit} aria-label="Condition">
      <FormRow stacked label="Name" htmlFor={`${id}-name`} id={`${id}-name-label`} hint="Optional. Shown on the condition's card. It does not change which releases match.">
        <TextInput
          id={`${id}-name`}
          autoComplete="off"
          maxLength={MAX_CONDITION_NAME}
          placeholder={conditionValue(condition) || info.label}
          value={condition.name}
          onChange={(e) => patch({ name: e.target.value })}
        />
      </FormRow>
      <FormRow stacked label="Type" id={`${id}-type`}>
        <Select
          field
          name="Condition type"
          value={info.label}
          items={TYPES.map((t) => ({ label: t.label, checked: t.type === condition.type, onSelect: () => { setCondition(setType(holder(condition), 0, t.type).conditions[0]!); setProblem(undefined); onType(t.type) } }))}
        />
      </FormRow>
      {info.entry === 'range' ? (
        <FormRow stacked label={info.field} id={`${id}-range`} error={problem}>
          <div className="format-range">{bound('min', 'From')}{bound('max', 'To')}</div>
        </FormRow>
      ) : (
        <FormRow stacked label={info.field} htmlFor={info.entry === 'choice' ? undefined : `${id}-value`} id={`${id}-value-label`} error={problem}
          hint={info.entry === 'pattern' ? 'A regular expression. Case does not matter. Look-around such as (?=…) and back-references work.' : info.hint}>
          {info.entry === 'choice' ? (
            <Select
              field
              name={info.field}
              value={info.choices?.find((c) => c.value === condition.value)?.label ?? condition.value}
              items={choicesOf(condition).map((c) => ({ label: c.label, checked: c.value === condition.value, onSelect: () => patch({ value: c.value }) }))}
            />
          ) : (
            <TextInput
              id={`${id}-value`}
              inputMode={info.entry === 'number' ? 'numeric' : undefined}
              autoComplete="off"
              spellCheck={false}
              placeholder={info.placeholder}
              value={condition.value}
              aria-invalid={problem ? true : undefined}
              data-autofocus=""
              onChange={(e) => patch({ value: e.target.value })}
            />
          )}
        </FormRow>
      )}
      <ToggleList>
        <ToggleRow label="Required" hint="A release must match this condition. If off, a release can match another condition of the same type instead." checked={condition.required} onChange={(on) => patch({ required: on })} />
        <ToggleRow label="Negated" hint="Turns the condition around: a release that matches the value fails it." checked={condition.negate} onChange={(on) => patch({ negate: on })} />
      </ToggleList>
    </form>
  )
}

/** Parses a release name with moss and says whether the unsaved format matches it. Nothing is stored. */
function TryRelease({ draft }: { draft: Draft }) {
  const test = useTestRelease()
  const inputId = useId()
  const [name, setName] = useState('')
  const [original, setOriginal] = useState<ReleaseLanguage>()
  const [result, setResult] = useState<CustomFormatTest>()
  const [message, setMessage] = useState<string>()

  const run = (event: FormEvent) => {
    event.preventDefault()
    if (!name.trim()) return setMessage('Type a release name.')
    const found = problemWith(draft)
    if (found) return setMessage('Fix the format first: ' + found.text)
    setMessage(undefined)
    test.mutate(
      { name: name.trim(), format: toInput(draft), ...(original ? { original_language: original } : {}) },
      {
        onSuccess: setResult,
        onError: (error) => { setResult(undefined); setMessage(refusalFor(error).text) },
      },
    )
  }

  const parsed = result?.parsed
  const facts = parsed && [
    parsed.title && (parsed.year ? `${parsed.title} (${parsed.year})` : parsed.title),
    parsed.quality,
    parsed.group && `group ${parsed.group}`,
    parsed.edition,
    ...parsed.languages,
  ].filter(Boolean)

  return (
    <section className="drawer-section format-try" aria-label="Try a release">
      <h3>Try a release</h3>
      <p className="drawer-note">Type a release name to see what kownip reads from it and whether this format matches.</p>
      <form className="format-try-form" onSubmit={run}>
        <label className="sr" htmlFor={inputId}>Release name</label>
        <TextInput id={inputId} value={name} onChange={(e) => setName(e.target.value)} placeholder="The.Movie.2020.1080p.BluRay.x264-GRP" autoComplete="off" spellCheck={false} />
        <button className="btn" type="submit" disabled={test.isPending}>{test.isPending ? 'Testing…' : 'Test'}</button>
        {draft.conditions.some((c) => c.type === 'language') && (
          <span className="format-try-language">
            <Select
              name="Original language of the title"
              value={original ?? 'Not known'}
              items={[{ label: 'Not known', checked: !original, onSelect: () => setOriginal(undefined) },
                ...RELEASE_LANGUAGES.map((language) => ({ label: language, checked: language === original, onSelect: () => setOriginal(language) }))]}
            />
          </span>
        )}
      </form>
      {message && <p className="form-error" role="alert">{message}</p>}
      {result && facts && (
        <div className="format-result" role="status">
          <p className="format-verdict" data-match={result.draft_matches ? '' : undefined}>
            {result.draft_matches ? 'This format matches.' : 'This format does not match.'}
          </p>
          <p className="drawer-note">{facts.join(' · ')}</p>
          {result.matches.length > 0 && <p className="drawer-note">Saved formats that match: {result.matches.map((m) => m.name).join(', ')}.</p>}
        </div>
      )}
    </section>
  )
}
