import { useId, useLayoutEffect, useRef, type ComponentProps, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { CheckboxMarkIcon, ChevronIcon } from '../icons'
import { Menu, type MenuEntry } from './Menu'
import { SPRING, glide, glideAt } from '../motion/spring'
import './Fields.css'

/** A text or number field at the control height. Label it with `aria-label` or an outer label. */
export function TextInput({ className, ...rest }: ComponentProps<'input'>) {
  return <input className={['kow-input', className].filter(Boolean).join(' ')} {...rest} />
}

/** How far (percent of its width) the glass may pass the end of the track: the track's padding. What is more is a squeeze. */
const WALL = 5
/** How much longer the glass gets at full speed, and the speed (percent of its width per second) that does it. */
const STRETCH = 0.32
const FULL_SPEED = 900

/** The look of the glass on its way to option `at` of `count`: `x` is how far it is from there and `v` its speed, in percent of its
    width. It is longer and lower while it is fast, and it is squeezed against the end of the track that it runs into. */
export function glassFrame(at: number, count: number, x: number, v: number): { translate: string; scale: string } {
  const last = (count - 1) * 100
  const place = at * 100 + x
  const shown = Math.min(last + WALL, Math.max(-WALL, place))
  // What the wall takes goes off the length, and the side at the wall stays there.
  const squeeze = Math.min(30, Math.abs(place - shown) * 1.6)
  const stretch = STRETCH * Math.min(1, Math.abs(v) / FULL_SPEED) * (squeeze ? 0 : 1)
  const long = 1 + stretch - squeeze / 100
  const middle = shown + (Math.sign(place - shown) * squeeze) / 2
  return { translate: `${middle}%`, scale: `${long} ${1 - stretch * 0.45 + squeeze / 250}` }
}

/** The glass of an icon `Segmented` goes to the option that was chosen on the `bouncy` spring. It moves by `translate` and `scale`
    only, so the browser goes on with it while the page renders the other view (ViewSwitch). */
function useBouncyGlass(at: number, count: number) {
  const glass = useRef<HTMLElement>(null)
  const shown = useRef(at)
  useLayoutEffect(() => {
    const before = shown.current
    shown.current = at
    const el = glass.current
    if (!el || before < 0 || before === at) return
    const { from: [off = 0], speed } = glideAt(el, 1)
    glide(el, { from: [(before - at) * 100 + off], speed, spring: SPRING.bouncy, frame: ([x = 0], [v = 0]) => glassFrame(at, count, x, v) })
  }, [at, count])
  return glass
}

/** A short set of exclusive choices drawn as one glass capsule, in which the chosen one is lit. It is a
    radio group, so arrows move and select. More than four options belong in a menu, not here.
    With `icons`, each option shows its icon in a square segment, and its text (from `labels`, else the value)
    becomes the option's accessible name and tooltip. */
export function Segmented({
  label, options, labels, icons, value, disabled = false, disabledOptions, onChange,
}: {
  label: string
  options: string[]
  /** Text to show for an option whose value reads badly (`tmdb` shown as "TMDB"); the value is still what is chosen. */
  labels?: Record<string, string>
  /** An icon for each option; the control then shows icons only. */
  icons?: Record<string, ReactNode>
  value: string
  disabled?: boolean
  /** Options that show but cannot be chosen; the rest of the control still works. */
  disabledOptions?: string[]
  onChange: (value: string) => void
}) {
  const name = useId()
  const at = options.indexOf(value)
  const glass = useBouncyGlass(at, options.length)
  return (
    <div className={icons ? 'kow-segmented kow-segmented-icons' : 'kow-segmented'} role="radiogroup" aria-label={label} data-material="control" data-disabled={disabled || undefined}>
      {icons && at >= 0 && <i ref={glass} className="kow-segmented-glass" aria-hidden="true" style={{ translate: `${at * 100}%` }} />}
      {options.map((option) => {
        const text = labels?.[option] ?? option
        return (
          <label key={option} data-option={option} title={icons ? text : undefined}>
            <input
              type="radio"
              name={name}
              value={option}
              checked={option === value}
              disabled={disabled || disabledOptions?.includes(option)}
              aria-label={icons ? text : undefined}
              onChange={() => onChange(option)}
            />
            <span>{icons ? icons[option] : text}</span>
          </label>
        )
      })}
    </div>
  )
}

/** A tick box. It is a native checkbox (so Space, forms and screen readers work) with the drawn box on top: `--well`
    with a `--control` hairline at rest, `--accent` with a `--ground` tick when checked or mixed. Pass `label` for a
    box with text beside it (the whole row is the target); without it, give `aria-label` and wrap it in your own
    label or row. `indeterminate` is for a parent of a partly chosen set. */
export function Checkbox({
  label, indeterminate = false, className, ...rest
}: Omit<ComponentProps<'input'>, 'type' | 'children'> & { label?: string; indeterminate?: boolean }) {
  const ref = useRef<HTMLInputElement>(null)
  useLayoutEffect(() => { if (ref.current) ref.current.indeterminate = indeterminate }, [indeterminate])
  const box = (
    <span className={['kow-check', className].filter(Boolean).join(' ')}>
      <input ref={ref} type="checkbox" {...rest} />
      <span className="kow-check-box" aria-hidden="true">
        <CheckboxMarkIcon />
      </span>
    </span>
  )
  return label ? <label className="kow-check-row">{box}<span>{label}</span></label> : box
}

/** An on/off switch with its label. A button, so Space and Enter work natively. A `hint` shows under the label
    and is the switch's description, not part of its name. `text` shows in place of the label, which stays the name: "On"
    in a row that shows the name already. */
export function Switch({ label, text, hint, checked, disabled = false, onChange }: { label: string; text?: string; hint?: string; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void }) {
  const id = useId()
  return (
    <button type="button" role="switch" aria-checked={checked} disabled={disabled} className="kow-switch" onClick={() => onChange(!checked)}
      aria-label={text && label} aria-labelledby={hint ? `${id}-label` : undefined} aria-describedby={hint ? `${id}-hint` : undefined}>
      <span className="kow-switch-track" aria-hidden="true" data-material="edge"><span className="kow-switch-thumb" /></span>
      {hint
        ? <span className="kow-switch-text"><span id={`${id}-label`} className="kow-switch-label">{label}</span><span id={`${id}-hint`} className="kow-switch-hint">{hint}</span></span>
        : <span className="kow-switch-label">{text ?? label}</span>}
    </button>
  )
}

export interface Choice { value: string; label: string; hint?: string; disabled?: boolean; /** Draws the label in its own face, e.g. `{ fontFamily }`. */ style?: CSSProperties }

/** A vertical single-select list (radio group) for choices that need a hint or can be unavailable. Use Segmented for a short row.
    The hint sits at the row's right; `stacked` puts it under the label, for a hint that is a sentence. */
export function ChoiceList({ label, choices, value, onChange, stacked = false }: { label: string; choices: Choice[]; value: string; onChange: (value: string) => void; stacked?: boolean }) {
  const name = useId()
  return (
    <div className="kow-choices" role="radiogroup" aria-label={label} data-stacked={stacked || undefined}>
      {choices.map((c) => (
        <label key={c.value} className="kow-choice" data-disabled={c.disabled || undefined}>
          <input type="radio" name={name} value={c.value} checked={c.value === value} disabled={c.disabled} onChange={() => onChange(c.value)} />
          <span className="kow-choice-label" style={c.style}>{c.label}</span>
          {c.hint && <span className="kow-choice-hint">{c.hint}</span>}
        </label>
      ))}
    </div>
  )
}

/** A labelled range slider that shows its value. `format` turns the number into the shown text. */
export function Slider({
  label, value, min, max, step = 1, unit = '', format, disabled = false, onChange,
}: {
  label: string
  value: number
  min: number
  max: number
  step?: number
  /** Appended to the value when `format` is not given, e.g. "%". */
  unit?: string
  format?: (value: number) => string
  disabled?: boolean
  onChange: (value: number) => void
}) {
  const id = useId()
  const text = format ? format(value) : `${value}${unit}`
  const span = max - min
  const fill = span > 0 ? Math.min(100, Math.max(0, ((value - min) / span) * 100)) : 0
  return (
    <div className="kow-slider" data-disabled={disabled || undefined}>
      <label htmlFor={id} className="kow-slider-label">{label}</label>
      <output htmlFor={id} className="kow-slider-value">{text}</output>
      <input
        id={id}
        type="range"
        className="kow-slider-input"
        min={min}
        max={max}
        step={step}
        value={value}
        disabled={disabled}
        aria-valuetext={text}
        style={{ '--fill': `${fill}%` } as CSSProperties}
        onChange={(e) => onChange(Number(e.target.value))}
      />
    </div>
  )
}

const sameColor = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

/** A row of colour swatches plus a custom colour. The value is a hex string like "#ffcc00". Swatches are a
    radio group, so arrows move and select; the custom swatch is selected when the value is not a preset. */
export function ColorField({
  label, value, swatches, disabled = false, onChange,
}: {
  label: string
  value: string
  swatches: string[]
  disabled?: boolean
  onChange: (value: string) => void
}) {
  const name = useId()
  const custom = !swatches.some((s) => sameColor(s, value))
  return (
    <div className="kow-colors" role="group" aria-label={label}>
      <div className="kow-colors-row" role="radiogroup" aria-label={`${label} presets`}>
        {swatches.map((color) => (
          <label key={color} className="kow-swatch">
            <input type="radio" name={name} value={color} aria-label={color} checked={sameColor(color, value)} disabled={disabled} onChange={() => onChange(color)} />
            <span style={{ background: color }} />
          </label>
        ))}
      </div>
      <label className="kow-swatch kow-swatch-custom" data-selected={custom || undefined}>
        <input type="color" aria-label={`${label} custom`} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} />
        <span style={custom ? { background: value } : undefined} />
      </label>
    </div>
  )
}

/** The standard dropdown: a pill that shows `name` and the current `value` and opens a short list (a single-choice
    `Menu`). With one choice or none it shows the value and does not open. `className` adds a variant to the pill.
    `glass` draws the pill as a `control` glass button (for use over a backdrop). `field` is for a form: the pill fills its row and drops the name, because the form's own label sits above it. */
export function Select({ name, value, items, className, menuClassName, field = false, glass = false, disabled = false, hideName = false, navigateOnArrows = false, compactIcon }: {
  name: string; value: string; items: MenuEntry[]; className?: string; menuClassName?: string; field?: boolean
  glass?: boolean; disabled?: boolean; hideName?: boolean; navigateOnArrows?: boolean; compactIcon?: ReactNode
}) {
  const cls = ['kow-select', field && 'is-field', className].filter(Boolean).join(' ')
  const key = field || hideName ? null : <span className="kow-select-k">{name}</span>
  const content = <>{key}<span className="kow-select-v">{value}</span>{compactIcon && <span className="kow-select-icon" aria-hidden="true">{compactIcon}</span>}</>
  if (items.length < 2) {
    return <span className={`${cls} is-static`} role="group" aria-disabled={disabled || undefined} aria-label={`${name}: ${value}`}>{content}</span>
  }
  return (
    <Menu label={name} panelClassName={menuClassName} selection="single" items={items} disabled={disabled} alignStart navigateOnArrows={navigateOnArrows} triggerClassName={cls} triggerMaterial={glass ? 'control' : undefined} triggerLabel={`${name}: ${value}`}>
      {content}<ChevronIcon />
    </Menu>
  )
}

const turn = (deg: number) => ((deg % 360) + 360) % 360

/** The dial's drawing, in a 100 unit box: an accent ring with a white dot on it at the angle. */
const DIAL_R = 40

/** A slider bent into a circle, for a direction in degrees clockwise from the right (0 right, 90 down, 180 left,
    270 up). It is an accent ring with a white dot circling on it where the angle points, and the value in the middle.
    Press or drag anywhere on it to move the dot there; it snaps to `step`. It is a slider for the keyboard and screen readers:
    arrows turn it by `step`, PageUp and PageDown by 45, Home goes to 0 and End to one step short of a full turn.
    Dragging never selects text on the page. */
export function AngleDial({
  label, value, step = 5, disabled = false, onChange,
}: {
  label: string
  value: number
  step?: number
  disabled?: boolean
  onChange: (value: number) => void
}) {
  const dial = useRef<HTMLDivElement>(null)
  const point = (e: PointerEvent<HTMLDivElement>) => {
    const box = dial.current?.getBoundingClientRect()
    if (!box) return
    const deg = (Math.atan2(e.clientY - (box.top + box.height / 2), e.clientX - (box.left + box.width / 2)) * 180) / Math.PI
    const next = turn(Math.round(deg / step) * step)
    if (next !== turn(value)) onChange(next)
  }
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const by: Record<string, number> = { ArrowRight: step, ArrowUp: step, ArrowLeft: -step, ArrowDown: -step, PageUp: 45, PageDown: -45 }
    if (e.key in by) onChange(turn(value + by[e.key]!))
    else if (e.key === 'Home') onChange(0)
    else if (e.key === 'End') onChange(turn(360 - step))
    else return
    e.preventDefault()
  }
  // A drag must not select the text it passes over. Stopping the press default does most of it; the page-wide
  // setting covers a pointer that leaves the dial mid-drag, and is always put back when the drag ends.
  const release = () => document.body.style.removeProperty('user-select')
  const rad = (value * Math.PI) / 180
  return (
    <div
      ref={dial}
      className="kow-dial"
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={label}
      aria-orientation="horizontal"
      aria-valuemin={0}
      aria-valuemax={360}
      aria-valuenow={value}
      aria-valuetext={`${Math.round(value)}°`}
      aria-disabled={disabled || undefined}
      data-disabled={disabled || undefined}
      onKeyDown={disabled ? undefined : onKeyDown}
      onMouseDown={(e) => e.preventDefault()}
      onPointerDown={(e) => {
        if (disabled) return
        e.preventDefault()
        e.currentTarget.focus()
        e.currentTarget.setPointerCapture(e.pointerId)
        document.body.style.setProperty('user-select', 'none')
        point(e)
      }}
      onPointerMove={(e) => { if (!disabled && e.currentTarget.hasPointerCapture(e.pointerId)) point(e) }}
      onPointerUp={release}
      onPointerCancel={release}
      onLostPointerCapture={release}
    >
      <svg viewBox="0 0 100 100" aria-hidden="true">
        <circle className="kow-dial-track" cx="50" cy="50" r={DIAL_R} />
        <circle className="kow-dial-dot" cx={50 + DIAL_R * Math.cos(rad)} cy={50 + DIAL_R * Math.sin(rad)} r="8" />
      </svg>
      <output className="kow-dial-value">{Math.round(value)}°</output>
    </div>
  )
}
