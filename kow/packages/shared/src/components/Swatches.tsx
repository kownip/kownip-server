import { useRef, type KeyboardEvent } from 'react'
import './Swatches.css'

export interface SwatchOption { id: string; label: string }

/** A row of round colour dots, each with its name under it: a radio group for a few colour choices where a Segmented
    does not fit (a phone). The dots are spread evenly across the row. A dot is `[data-swatch="<id>"]` and draws that
    element's `--logo-1/2/3` gradient, so its colours come from the stylesheet (tokens/schemes.css for the colour
    schemes), never from here. Arrows, Home and End move and choose. */
export function Swatches({ label, options, value, onChange }: {
  label: string
  options: readonly SwatchOption[]
  value: string
  onChange: (id: string) => void
}) {
  const row = useRef<HTMLDivElement>(null)

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const at = options.findIndex((o) => o.id === value)
    const to = { ArrowRight: at + 1, ArrowDown: at + 1, ArrowLeft: at - 1, ArrowUp: at - 1, Home: 0, End: options.length - 1 }[event.key]
    if (to === undefined) return
    event.preventDefault()
    const next = options[(to + options.length) % options.length]
    if (!next) return
    if (next.id !== value) onChange(next.id)
    row.current?.querySelector<HTMLElement>(`[data-option="${CSS.escape(next.id)}"]`)?.focus()
  }

  return (
    <div className="kow-swatches" role="radiogroup" aria-label={label} ref={row}>
      {options.map((option) => (
        <button
          key={option.id}
          type="button"
          role="radio"
          className="kow-swatches-option"
          data-option={option.id}
          aria-checked={option.id === value}
          tabIndex={option.id === value ? 0 : -1}
          onClick={() => { if (option.id !== value) onChange(option.id) }}
          onKeyDown={onKeyDown}
        >
          <span className="kow-swatches-dot" data-swatch={option.id} aria-hidden="true" />
          <span className="kow-swatches-name">{option.label}</span>
        </button>
      ))}
    </div>
  )
}
