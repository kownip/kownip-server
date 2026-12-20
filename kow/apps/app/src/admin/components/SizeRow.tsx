import { useId, useRef, useState, type FocusEvent } from 'react'
import { ResetIcon, TextInput, describeError, isCommitEnter, useBrief } from '@kow/shared'
import { type Quality, type SizeLimits, useResetQualityLimits, useSetQualityLimits, useSetQualityTitle } from '../api/queries/qualities'
import './SizeRow.css'
import { SizeSlider } from './SizeSlider'
import { EPISODE_MINUTES, FILM_MINUTES, limitByRuntime, limitText, perHour, readLimits, sameLimits, sizeRange } from '../pages/acquisitionModel'

/** One quality's size limits. The three fields save when focus leaves the row, if they changed and read as
    valid. A wrong value stays in the field with the reason beside it; nothing is sent. */
export function SizeRow({ quality, onSaved }: { quality: Quality; onSaved: (message: string) => void }) {
  const set = useSetQualityLimits()
  const reset = useResetQualityLimits()
  const setTitle = useSetQualityTitle()
  const titleId = useId()
  const [title, setTitleText] = useState(quality.title)
  const ids = { min: useId(), preferred: useId(), max: useId() }
  const [text, setText] = useState({ min: limitText(quality.limits.min), preferred: limitText(quality.limits.preferred), max: limitText(quality.limits.max) })
  const [error, setError] = useState<string>()
  const [stamp, setStamp] = useBrief<true>()
  const row = useRef<HTMLLIElement>(null)

  // The saved limits are the source of truth: when they change (a save, a reset), the fields show them. The
  // state is adjusted while rendering, which React allows, so no extra render shows the old text.
  const { min, preferred, max } = quality.limits
  const saved = `${min}|${preferred}|${max}`
  const [seen, setSeen] = useState(saved)
  if (seen !== saved) {
    setSeen(saved)
    setText({ min: limitText(min), preferred: limitText(preferred), max: limitText(max) })
    setError(undefined)
  }

  // The same for the title.
  const [seenTitle, setSeenTitle] = useState(quality.title)
  if (seenTitle !== quality.title) {
    setSeenTitle(quality.title)
    setTitleText(quality.title)
  }


  const persist = (limits: SizeLimits) => {
    if (sameLimits(limits, quality.limits)) return
    set.mutate(
      { key: quality.key, limits },
      {
        onSuccess: () => setStamp(true),
        onError: (err) => setError(`Couldn't save ${quality.name}. ${describeError(err, '').message}`),
      },
    )
  }

  const saveTitle = () => {
    if (title.trim() === quality.title) return
    setTitle.mutate(
      { key: quality.key, title },
      {
        onSuccess: () => setStamp(true),
        onError: (err) => setError(`Couldn't save the title of ${quality.name}. ${describeError(err, '').message}`),
      },
    )
  }

  const leave = (event: FocusEvent) => {
    if (row.current?.contains(event.relatedTarget as Node | null)) return
    const read = readLimits(text.min, text.preferred, text.max)
    if ('error' in read) return setError(read.error)
    setError(undefined)
    persist(read.limits)
  }

  // The slider shows what the fields say; while a field holds a wrong value it shows the saved limits.
  const shown = (() => {
    const read = readLimits(text.min, text.preferred, text.max)
    return 'limits' in read ? read.limits : quality.limits
  })()
  const slide = (limits: SizeLimits) => {
    setText({ min: limitText(limits.min), preferred: limitText(limits.preferred), max: limitText(limits.max) })
    setError(undefined)
  }

  const doReset = () =>
    reset.mutate(quality.key, {
      onSuccess: () => onSaved(`Reset ${quality.name} to its default sizes.`),
      onError: (err) => setError(`Couldn't reset ${quality.name}. ${describeError(err, '').message}`),
    })

  const tipId = useId()
  const field = (name: 'min' | 'preferred' | 'max', label: string, placeholder: string, none: string) => (
    <div className="size-field">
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
      <button type="button" className="size-hour" aria-describedby={`${tipId}-${name}`}>
        {perHour(shown[name])}
        <span id={`${tipId}-${name}`} role="tooltip" data-material="tip" className="size-tip">
          <strong>{label} limits</strong>
          {limitByRuntime(shown[name], none).map((line) => <span key={line}>{line}</span>)}
        </span>
      </button>
    </div>
  )

  return (
    <li ref={row} className="size-row" onBlur={leave} data-customized={quality.customized || undefined}>
      <div className="size-name">
        <span className="size-title">{quality.name}</span>
        <label className="size-title-label" htmlFor={titleId}>Title for {quality.name}</label>
        <TextInput
          id={titleId}
          className="size-title-input"
          autoComplete="off"
          maxLength={100}
          placeholder={quality.name}
          value={title}
          onChange={(e) => setTitleText(e.target.value)}
          onBlur={saveTitle}
          onKeyDown={(e) => { if (isCommitEnter(e)) e.currentTarget.blur() }}
        />
        <span className="size-range">
          <span>{EPISODE_MINUTES} min: {sizeRange(quality.limits, EPISODE_MINUTES)}</span>
          <span>{FILM_MINUTES} min: {sizeRange(quality.limits, FILM_MINUTES)}</span>
        </span>
        {error && <span className="size-error" role="alert">{error}</span>}
      </div>
      <SizeSlider limits={shown} name={quality.name} onChange={slide} onCommit={persist} />
      <div className="size-fields">
        {field('min', 'Minimum', '0', 'No minimum for any runtime')}
        {field('preferred', 'Preferred', 'None', 'No limit for any runtime')}
        {field('max', 'Maximum', 'None', 'No limit for any runtime')}
        <button type="button" className="size-reset" aria-label={`Reset ${quality.name} to default`} disabled={!quality.customized || reset.isPending} onClick={doReset}>
          <ResetIcon />
        </button>
        <span className="size-stamp" role="status">{stamp ? 'Saved' : ''}</span>
      </div>
    </li>
  )
}
