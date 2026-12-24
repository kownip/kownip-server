import { useEffect, useRef, useState } from 'react'
import { Segmented, TextInput, isCommitEnter } from '@kow/shared'

/** The stored values that are not a number of things. */
const AUTOMATIC = 0
const NO_LIMIT = -1

/** A limit that the server can choose itself: Automatic (with the number it comes to on this server), No limit, or a number.
    A choice saves at once. "Number" starts at the automatic number, and the field next to it changes it. */
export function LimitInput({ value, automatic, label, labelledBy, describedBy, invalid, disabled, onCommit, onInvalid }: {
  value: number
  automatic?: number
  label: string
  labelledBy: string
  describedBy: string
  invalid: boolean
  disabled: boolean
  onCommit: (value: number) => void
  onInvalid: (message: string | undefined) => void
}) {
  const mode = value === AUTOMATIC ? 'automatic' : value < 0 ? 'none' : 'number'
  const [text, setText] = useState(String(value))
  const typing = useRef(false)
  useEffect(() => {
    if (!typing.current) setText(String(value))
  }, [value])

  const commit = () => {
    typing.current = false
    const n = /^\d+$/.test(text.trim()) ? Number(text) : 0
    if (n < 1 || !Number.isSafeInteger(n)) { onInvalid('Enter a whole number of 1 or more.'); return }
    onInvalid(undefined)
    if (n !== value) onCommit(n)
  }

  return (
    <>
      {mode === 'number' && (
        <TextInput
          aria-labelledby={labelledBy}
          aria-describedby={describedBy}
          aria-invalid={invalid ? true : undefined}
          className="set-limit"
          inputMode="numeric"
          autoComplete="off"
          value={text}
          disabled={disabled}
          onChange={(e) => { typing.current = true; setText(e.target.value) }}
          onBlur={commit}
          onKeyDown={(e) => {
            if (isCommitEnter(e)) e.currentTarget.blur()
            if (e.key === 'Escape') { typing.current = false; setText(String(value)); onInvalid(undefined) }
          }}
        />
      )}
      <Segmented
        label={`${label}: how the limit is set`}
        options={['automatic', 'none', 'number']}
        labels={{ automatic: automatic ? `Automatic (${automatic})` : 'Automatic', none: 'No limit', number: 'Number' }}
        value={mode}
        disabled={disabled}
        onChange={(next) => {
          onInvalid(undefined)
          onCommit(next === 'automatic' ? AUTOMATIC : next === 'none' ? NO_LIMIT : automatic || 1)
        }}
      />
    </>
  )
}
