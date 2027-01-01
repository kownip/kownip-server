import { useId, useRef, useState, type FocusEvent } from 'react'
import { ResetIcon, TextInput } from '@kow/shared'
import type { SizeLimits } from '../api/queries/qualities'
import { limitText, perHour, readLimits, sameLimits } from '../pages/acquisitionModel'
import { SizeSlider } from './SizeSlider'
import './ProfileSizeRow.css'

interface ProfileSizeRowProps {
  /** The quality name. */
  name: string
  /** The global limits of the quality. */
  global: SizeLimits
  /** The limits this profile sets. Absent: the profile uses the global ones. */
  own?: SizeLimits
  /** Whether the profile accepts the quality. A quality it does not accept can still hold limits. */
  allowed: boolean
  /** A mistake moss reported for this quality. */
  problem?: string
  onChange: (limits: SizeLimits) => void
  onClear: () => void
}

/** One quality's size limits inside the profile editor. The slider and the fields show the limits in effect: the
    profile's own, else the global ones. A change that leaves the limits equal to the global ones stays no override. */
export function ProfileSizeRow({ name, global, own, allowed, problem, onChange, onClear }: ProfileSizeRowProps) {
  const effective = own ?? global
  const ids = { min: useId(), preferred: useId(), max: useId() }
  const row = useRef<HTMLLIElement>(null)
  const [text, setText] = useState({ min: limitText(effective.min), preferred: limitText(effective.preferred), max: limitText(effective.max) })
  const [error, setError] = useState<string>()

  // The profile's limits are the source of truth: when they change (a commit, "Use default"), the fields show them.
  const key = `${effective.min}|${effective.preferred}|${effective.max}`
  const [seen, setSeen] = useState(key)
  if (seen !== key) {
    setSeen(key)
    setText({ min: limitText(effective.min), preferred: limitText(effective.preferred), max: limitText(effective.max) })
    setError(undefined)
  }

  const read = readLimits(text.min, text.preferred, text.max)
  const shown = 'limits' in read ? read.limits : effective

  const commit = (limits: SizeLimits) => {
    if (!sameLimits(limits, effective)) onChange(limits)
  }
  const leave = (event: FocusEvent) => {
    if (row.current?.contains(event.relatedTarget as Node | null)) return
    if ('error' in read) return setError(read.error)
    setError(undefined)
    commit(read.limits)
  }
  const slide = (limits: SizeLimits) => {
    setText({ min: limitText(limits.min), preferred: limitText(limits.preferred), max: limitText(limits.max) })
    setError(undefined)
  }

  const field = (name: 'min' | 'preferred' | 'max', label: string, placeholder: string) => (
    <div className="psize-field">
      <label htmlFor={ids[name]}>{label}</label>
      <TextInput
        id={ids[name]}
        inputMode="decimal"
        autoComplete="off"
        placeholder={placeholder}
        value={text[name]}
        aria-invalid={error ? true : undefined}
        onChange={(e) => { setText({ ...text, [name]: e.target.value }); setError(undefined) }}
      />
      <span className="psize-hour">{perHour(shown[name])}</span>
    </div>
  )

  const shownError = error ?? problem
  return (
    <li ref={row} className="psize-row" data-own={own ? '' : undefined} data-allowed={allowed || undefined} onBlur={leave}>
      <div className="psize-head">
        <span className="psize-name">{name}</span>
        <span className="psize-state">{own ? 'Custom for This Profile' : 'Default'}</span>
        <button type="button" className="psize-reset" aria-label={`Use the default sizes for ${name}`} disabled={!own} onClick={onClear}>
          <ResetIcon />
        </button>
      </div>
      <SizeSlider limits={shown} name={name} onChange={slide} onCommit={commit} />
      <div className="psize-fields">
        {field('min', 'Minimum', '0')}
        {field('preferred', 'Preferred', 'None')}
        {field('max', 'Maximum', 'None')}
      </div>
      {own && (
        <span className="psize-global">
          Default: {perHour(global.min)} min, {perHour(global.preferred)} preferred, {perHour(global.max)} max
        </span>
      )}
      {shownError && <span className="psize-error" role="alert">{shownError}</span>}
    </li>
  )
}
