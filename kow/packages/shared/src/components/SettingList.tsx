// A phone-style grouped list of settings: inset groups with a small header and a one-line footer, and rows with the
// label on the left and the control or the value on the right. Shared, so the admin settings can use it later.
import type { ReactNode } from 'react'
import { AddIcon, ChevronIcon, ExternalIcon, MinusIcon } from '../icons'
import { Menu } from './Menu'
import { Switch } from './Fields'
import './SettingList.css'

/** One group: an optional header, the rows in an inset box, and a footer that says what the current choice does. */
export function SettingGroup({ title, footer, children }: { title?: string; footer?: ReactNode; children: ReactNode }) {
  return (
    <section className="kow-sgroup" aria-label={title}>
      {title && <h3 className="kow-sgroup-head">{title}</h3>}
      <div className="kow-sgroup-rows" data-material="well">{children}</div>
      {footer && <p className="kow-sgroup-foot">{footer}</p>}
    </section>
  )
}

/** A row: the label on the left, `children` (a control) on the right. */
export function SettingRow({ label, children }: { label: string; children?: ReactNode }) {
  return (
    <div className="kow-srow">
      <span className="kow-srow-label">{label}</span>
      <span className="kow-srow-end">{children}</span>
    </div>
  )
}

/** A row that opens another website in a new tab. The whole row is the link. */
export function SettingLinkRow({ label, href }: { label: string; href: string }) {
  return (
    <a className="kow-srow kow-srow--button" href={href} target="_blank" rel="noreferrer">
      <span className="kow-srow-label">{label}</span>
      <span className="kow-srow-end"><ExternalIcon className="kow-srow-chev" /></span>
    </a>
  )
}

/** A row that shows its value and opens a menu of the choices. The whole row is the button. */
export function SettingValueRow<T extends string>({ label, value, choices, disabled, onChange }: {
  label: string
  value: T
  choices: readonly { value: T; label: string }[]
  disabled?: boolean
  onChange: (value: T) => void
}) {
  const shown = choices.find((c) => c.value === value)?.label ?? value
  return (
    <Menu label={label} triggerClassName="kow-srow kow-srow--button" triggerLabel={`${label}: ${shown}`} triggerTitle={label} disabled={disabled} selection="single" phoneAlign="end"
      items={choices.map((c) => ({ label: c.label, checked: c.value === value, onSelect: () => { if (c.value !== value) onChange(c.value) } }))}>
      <span className="kow-srow-label">{label}</span>
      <span className="kow-srow-end"><span className="kow-srow-value">{shown}</span><ChevronIcon className="kow-srow-chev" /></span>
    </Menu>
  )
}

/** A row with a switch on the right. The whole row toggles it. */
export function SettingSwitchRow({ label, checked, disabled, onChange }: { label: string; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void }) {
  return <div className="kow-srow kow-srow--switch"><Switch label={label} checked={checked} disabled={disabled} onChange={onChange} /></div>
}

/** − value +: steps a number between `min` and `max`. `format` writes the value (for example "10 s"). */
export function Stepper({ label, value, min, max, step = 1, disabled, format = String, onChange }: {
  label: string
  value: number
  min: number
  max: number
  step?: number
  disabled?: boolean
  format?: (value: number) => string
  onChange: (value: number) => void
}) {
  const to = (v: number) => onChange(Math.min(max, Math.max(min, v)))
  return (
    <span className="kow-stepper" role="group" aria-label={label}>
      <button type="button" className="kow-stepper-btn" data-material="control" aria-label={`Decrease ${label.toLowerCase()}`} disabled={disabled || value <= min} onClick={() => to(value - step)}><MinusIcon /></button>
      <output className="kow-stepper-value" aria-live="polite">{format(value)}</output>
      <button type="button" className="kow-stepper-btn" data-material="control" aria-label={`Increase ${label.toLowerCase()}`} disabled={disabled || value >= max} onClick={() => to(value + step)}><AddIcon /></button>
    </span>
  )
}

/** A row with a stepper on the right. */
export function SettingStepperRow(props: Parameters<typeof Stepper>[0]) {
  return <SettingRow label={props.label}><Stepper {...props} /></SettingRow>
}
