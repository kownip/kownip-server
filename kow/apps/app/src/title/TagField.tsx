// The tags of a title as chips, with a text field to add one. The tags already in use (GET /admin/tags) that match
// the typed text show under the field as buttons (or the `known` tags, when the caller has them). A typed tag is checked
// by moss's rule before it is added.
import { useId, useState, type KeyboardEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { CloseIcon, TextInput } from '@kow/shared'
import { MAX_TAGS, normalizeTag, tagProblem } from './titleAdmin'
import { tagsQuery } from '../queries/titleAdmin'

/** The most suggestions shown at one time. */
const SUGGESTIONS = 8

export function TagField({ label, value, onChange, text, onText, error, known: given }: {
  label: string
  value: string[]
  onChange: (tags: string[]) => void
  /** The text in the field, not yet added. The caller holds it, so Save can add it too. */
  text: string
  onText: (text: string) => void
  /** A refusal from moss for the field. */
  error?: string
  /** The tags to suggest. Without it the field reads the tags in use from moss (an admin route). */
  known?: string[]
}) {
  const uid = useId()
  const [problem, setProblem] = useState<string | null>(null)
  const inUse = useQuery({ ...tagsQuery(), enabled: !given })
  const typed = normalizeTag(text)
  const suggestions = (given ?? inUse.data?.items.map((t) => t.name) ?? [])
    .filter((name) => !value.includes(name) && name.includes(typed))
    .slice(0, SUGGESTIONS)

  const add = (raw: string) => {
    const tag = normalizeTag(raw)
    const why = tagProblem(tag) ?? (value.length >= MAX_TAGS && !value.includes(tag) ? `Error: a title can have at most ${MAX_TAGS} tags.` : null)
    if (why) { setProblem(why); return }
    if (!value.includes(tag)) onChange([...value, tag].toSorted())
    onText('')
    setProblem(null)
  }
  const remove = (tag: string) => onChange(value.filter((t) => t !== tag))
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return
    if ((event.key === 'Enter' || event.key === ',') && text.trim()) {
      event.preventDefault()
      add(text)
    } else if (event.key === 'Enter') {
      // An empty field: Enter does not submit the form.
      event.preventDefault()
    } else if (event.key === 'Backspace' && !text && value.length > 0) {
      remove(value.at(-1)!)
    }
  }

  const shown = problem ?? error
  const hintId = `${uid}-hint`
  const errorId = `${uid}-error`
  return (
    <div className="tdf-field">
      <label htmlFor={uid}>{label}</label>
      <span id={hintId} className="tdf-hint">Tags pick the indexers and download clients this title can use. Press Enter to add a tag. Use the letters a to z, the digits 0 to 9 and "-".</span>
      {value.length > 0 && (
        <ul className="tdf-tags" aria-label={`${label}, chosen`}>
          {value.map((tag) => (
            <li key={tag} className="tdf-tag">
              <span>{tag}</span>
              <button type="button" className="tdf-tag-x" aria-label={`Remove tag ${tag}`} onClick={() => remove(tag)}><CloseIcon /></button>
            </li>
          ))}
        </ul>
      )}
      <TextInput id={uid} value={text} placeholder="Add a tag" enterKeyHint="enter" autoCapitalize="none" autoCorrect="off" spellCheck={false}
        aria-describedby={shown ? `${hintId} ${errorId}` : hintId} aria-invalid={shown ? true : undefined}
        onChange={(e) => { onText(e.currentTarget.value); setProblem(null) }} onKeyDown={onKeyDown} />
      {suggestions.length > 0 && (
        <div className="tdf-suggest" role="group" aria-label="Tags in Use">
          {suggestions.map((name) => (
            <button key={name} type="button" className="btn tdf-suggest-btn" onMouseDown={(e) => e.preventDefault()} onClick={() => add(name)}>{name}</button>
          ))}
        </div>
      )}
      {shown && <span id={errorId} className="tdf-error" role="alert">{shown}</span>}
    </div>
  )
}
