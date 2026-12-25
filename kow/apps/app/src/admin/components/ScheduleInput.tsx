import { useEffect, useEffectEvent, useId, useState } from 'react'
import { Select, TextInput } from '@kow/shared'
import { ApiError } from '@kow/shared'
import { checkSchedule, type ScheduleCheck } from '../api/queries/settings'
import {
  CUSTOM, MANUAL_PRESET, SCHEDULE_PRESETS, presetFor,
} from '../pages/scheduleModel'
import { shortMoment } from '../dates'
import './ScheduleInput.css'

/** How long typing pauses before the text goes to moss to be checked. */
const CHECK_DELAY_MS = 400

type Check = { state: 'checking' } | { state: 'ok'; result: ScheduleCheck } | { state: 'bad'; message: string }
/** What moss said about one text. */
type Answer = { text: string; check: Check }

/** A schedule: a preset, or custom text that is a duration (`6h`) or cron (`0 3 * * *`, `@daily`).
    Custom text is checked by moss as it is typed. `onChange` gets the text and whether moss accepts it,
    so the form can keep Save off while it is not. */
export function ScheduleInput({ value, label, allowManual = false, disabled, onChange }: {
  value: string
  label: string
  allowManual?: boolean
  disabled?: boolean
  onChange: (text: string, valid: boolean) => void
}) {
  const noteId = useId()
  const [custom, setCustom] = useState(presetFor(value, allowManual) === CUSTOM)
  const [text, setText] = useState(value)
  const [answer, setAnswer] = useState<Answer>()
  // The answer counts only for the text it was given for; until then the text is being checked.
  const check: Check = answer && answer.text === text.trim() ? answer.check : { state: 'checking' }

  // A new value from outside replaces the text (set during render, not in an effect).
  const [seen, setSeen] = useState(value)
  if (seen !== value) {
    setSeen(value)
    setText(value)
    setCustom(presetFor(value, allowManual) === CUSTOM)
  }

  const report = useEffectEvent(onChange)
  // Every shown value is checked, so the readout and the error always match what is in the field.
  useEffect(() => {
    let live = true
    const timer = setTimeout(() => {
      checkSchedule(text.trim(), allowManual).then(
        (result) => {
          if (!live) return
          setAnswer({ text: text.trim(), check: { state: 'ok', result } })
          report(text.trim(), true)
        },
        (e: unknown) => {
          if (!live) return
          setAnswer({ text: text.trim(), check: { state: 'bad', message: e instanceof ApiError ? e.message : 'Could not check this schedule.' } })
          report(text.trim(), false)
        },
      )
    }, CHECK_DELAY_MS)
    return () => { live = false; clearTimeout(timer) }
  }, [text, allowManual])

  const choose = (next: string) => {
    if (next === CUSTOM) { setCustom(true); return }
    setCustom(false)
    setText(next)
    onChange(next, true)
  }

  const items = [
    ...(allowManual ? [MANUAL_PRESET] : []),
    ...SCHEDULE_PRESETS,
    { value: CUSTOM, label: 'Custom…' },
  ]
  const shown = custom ? CUSTOM : presetFor(text, allowManual)

  return (
    <div className="schedule-input">
      <Select
        name={label}
        field
        disabled={disabled}
        value={items.find((i) => i.value === shown)?.label ?? 'Custom…'}
        items={items.map((i) => ({ label: i.label, checked: i.value === shown, onSelect: () => choose(i.value) }))}
      />
      {custom && (
        <TextInput
          aria-label={`${label} text`}
          aria-describedby={noteId}
          aria-invalid={check.state === 'bad' ? true : undefined}
          autoComplete="off"
          spellCheck={false}
          placeholder="6h or 0 3 * * *"
          value={text}
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
        />
      )}
      <div id={noteId} className="schedule-note" aria-live="polite">
        {check.state === 'bad' && <p className="schedule-error" role="alert">{check.message}</p>}
        {check.state === 'ok' && check.result.next_runs.length > 0 && (
          <p>
            Next: {check.result.next_runs.map((r) => shortMoment(r)).join(' · ')}
            {check.result.kind === 'cron' ? ` (${check.result.time_zone})` : ''}
          </p>
        )}
        {check.state === 'ok' && check.result.kind === 'cron' && check.result.schedule !== text.trim() && (
          <p>Stored as <code>{check.result.schedule}</code></p>
        )}
      </div>
    </div>
  )
}
