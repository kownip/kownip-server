import { useEffect, useId, useRef, useState, type FormEvent } from 'react'
import { Checkbox, ErrorPanel, Select, SkeletonBar, Surface, TextInput, useToast } from '@kow/shared'
import { FormRow } from './FormRow'
import { FormSection } from './FormSection'
import { SaveBar } from './SaveBar'
import { type NamingSettings, type NamingTest, useNaming, useSaveNaming, useTestNaming } from '../api/queries/naming'
import {
  COLON_CHOICES, EPISODE_FIELDS, GROUP_FIELDS, MOVIE_FIELDS, MULTI_EPISODE_CHOICES,
  fromSettings, insertToken, problemsFrom, sameDraft, toConfig,
  type FieldInfo, type FormatField, type NamingDraft, type NamingProblems,
} from '../pages/namingModel'
import './NamingPanel.css'

/** How long typing must pause before moss names the samples again. */
const SAMPLE_DELAY_MS = 400

/** The Naming tab of Acquisition: the formats that name movie and episode files and their folders, as in Sonarr and
    Radarr. One form with Save; each format shows the name it makes for moss's sample movie or episode as you type. */
export function NamingPanel() {
  const namingQ = useNaming()
  if (namingQ.isPending) {
    return (
      <div className="naming-loading" aria-label="Loading">
        <SkeletonBar width={160} />
        <SkeletonBar width="70%" />
        <SkeletonBar width="60%" />
      </div>
    )
  }
  if (namingQ.isError && !namingQ.data) {
    return <ErrorPanel error={namingQ.error} title="Couldn't load the naming settings" onRetry={() => void namingQ.refetch()} />
  }
  return <NamingForm settings={namingQ.data!} />
}

function NamingForm({ settings }: { settings: NamingSettings }) {
  const toast = useToast()
  const save = useSaveNaming()
  const test = useTestNaming()
  const formId = useId()
  const saved = fromSettings(settings)
  const [draft, setDraft] = useState<NamingDraft>(saved)
  const [problems, setProblems] = useState<NamingProblems>({ fields: {} })
  const [samples, setSamples] = useState<NamingTest>()
  const inputs = useRef(new Map<FormatField, HTMLInputElement>())
  const dirty = !sameDraft(draft, saved)

  // Name the samples again a moment after the last change. A refusal from the test is shown as it would be on save.
  const testRef = useRef(test.mutate)
  useEffect(() => { testRef.current = test.mutate })
  const config = JSON.stringify(toConfig(draft))
  useEffect(() => {
    const timer = window.setTimeout(() => {
      testRef.current(JSON.parse(config), {
        onSuccess: (names) => { setSamples(names); setProblems((p) => (p.form || Object.keys(p.fields).length ? { fields: {} } : p)) },
        // Keep the last names that worked: one bad field should not blank the examples of the others.
        onError: (error) => setProblems(problemsFrom(error)),
      })
    }, SAMPLE_DELAY_MS)
    return () => window.clearTimeout(timer)
  }, [config])

  const setFormat = (field: FormatField, value: string) => setDraft((d) => ({ ...d, formats: { ...d.formats, [field]: value } }))

  const addToken = (field: FormatField, token: string) => {
    const input = inputs.current.get(field)
    const text = draft.formats[field]
    const { text: next, caret } = insertToken(text, token, input?.selectionStart ?? text.length, input?.selectionEnd ?? text.length)
    setFormat(field, next)
    requestAnimationFrame(() => { input?.focus(); input?.setSelectionRange(caret, caret) })
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    save.mutate(toConfig(draft), {
      onSuccess: (next) => { setDraft(fromSettings(next)); toast('Saved the naming settings.') },
      onError: (error) => setProblems(problemsFrom(error)),
    })
  }

  const row = (info: FieldInfo) => {
    const id = `${formId}-${info.field}`
    const sample = info.sample ? samples?.[info.sample] : undefined
    const tokens = info.tokens ? settings.tokens[info.tokens] : []
    return (
      <FormRow key={info.field} label={info.label} htmlFor={id} error={problems.fields[info.field]}>
        <TextInput
          id={id}
          ref={(el) => { if (el) inputs.current.set(info.field, el); else inputs.current.delete(info.field) }}
          className="naming-input"
          value={draft.formats[info.field]}
          onChange={(e) => setFormat(info.field, e.target.value)}
          spellCheck={false}
          autoComplete="off"
          aria-invalid={problems.fields[info.field] ? true : undefined}
        />
        {info.sample && (
          <p className="naming-sample" aria-live="polite">
            <span className="naming-sample-k">Example</span>
            <code>{sample || '(empty)'}</code>
          </p>
        )}
        {info.hint && <p className="form-row-hint">{info.hint}</p>}
        {tokens.length > 0 && (
          <details className="naming-tokens">
            <summary>Tokens</summary>
            <div className="naming-token-list" aria-label={`Tokens for ${info.label}`}>
              {tokens.map((token) => (
                <button key={token} type="button" className="card-chip naming-token" onClick={() => addToken(info.field, token)}>
                  {`{${token}}`}
                </button>
              ))}
            </div>
          </details>
        )}
      </FormRow>
    )
  }

  const colonLabel = COLON_CHOICES.find((c) => c.value === draft.colon)?.label ?? draft.colon
  const multi = MULTI_EPISODE_CHOICES.find((c) => c.value === draft.multiEpisode)

  return (
    <form id={formId} className="naming-form" onSubmit={submit} aria-label="File naming">
      <FormSection title="Characters" about="What happens to characters a file name cannot hold, and to a colon in a title.">
        <Surface variant="panel" className="naming-panel">
          <FormRow label="Illegal characters" htmlFor={`${formId}-illegal`} hint="Off: kownip removes them.">
            <Checkbox
              id={`${formId}-illegal`}
              label="Replace illegal characters"
              checked={draft.replaceIllegal}
              onChange={(e) => setDraft({ ...draft, replaceIllegal: e.target.checked })}
            />
          </FormRow>
          <FormRow label="Colon replacement" id={`${formId}-colon`} error={problems.fields.colon}>
            <Select
              field
              name="Colon replacement"
              value={colonLabel}
              items={COLON_CHOICES.map((c) => ({ label: c.label, checked: c.value === draft.colon, onSelect: () => setDraft({ ...draft, colon: c.value }) }))}
            />
            {draft.colon === 'custom' && (
              <TextInput
                aria-label="Custom colon replacement"
                className="naming-input"
                value={draft.colonCustom}
                onChange={(e) => setDraft({ ...draft, colonCustom: e.target.value })}
                autoComplete="off"
              />
            )}
            {draft.colon === 'smart' && <p className="form-row-hint">{'": " becomes " - ", then ":" becomes "-".'}</p>}
          </FormRow>
        </Surface>
      </FormSection>

      <FormSection title="Movies" about="The name of a movie file and its folder. The tokens are the ones Radarr uses.">
        <Surface variant="panel" className="naming-panel">{MOVIE_FIELDS.map(row)}</Surface>
      </FormSection>

      <FormSection title="Episodes" about="The name of an episode file, its series folder and its season folder. The tokens are the ones Sonarr uses.">
        <Surface variant="panel" className="naming-panel">
          {EPISODE_FIELDS.slice(0, 3).map(row)}
          <FormRow label="Multi-episode style" id={`${formId}-multi`} error={problems.fields.multi_episode} hint={multi ? `Example: ${multi.example}` : undefined}>
            <Select
              field
              name="Multi-episode style"
              value={multi?.label ?? draft.multiEpisode}
              items={MULTI_EPISODE_CHOICES.map((c) => ({ label: c.label, checked: c.value === draft.multiEpisode, onSelect: () => setDraft({ ...draft, multiEpisode: c.value }) }))}
            />
          </FormRow>
          {EPISODE_FIELDS.slice(3).map(row)}
        </Surface>
      </FormSection>

      <FormSection title="Release group" about="A file with no release group in its name still gets one where a format asks for it.">
        <Surface variant="panel" className="naming-panel">{GROUP_FIELDS.map(row)}</Surface>
      </FormSection>

      <div className="naming-actions">
        <SaveBar always dirty={dirty} pending={save.isPending} error={problems.form} onDiscard={() => { setDraft(saved); setProblems({ fields: {} }) }} />
      </div>
    </form>
  )
}
