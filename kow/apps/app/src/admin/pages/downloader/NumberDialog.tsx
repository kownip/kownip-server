import { useId, useState, type FormEvent } from 'react'
import { Drawer, TextInput, DrawerCancel, useChanged } from '@kow/shared'

/** A dialog that asks for one number: a custom pause, a custom speed limit. It says why a number is refused, and it
    sends only a number the person typed and the range allows. */
export function NumberDialog({ title, label, unit, initial, min, max, step, confirm, tooLow, tooHigh, onSubmit, onClose }: {
  title: string
  label: string
  unit: string
  initial?: number
  min: number
  max: number
  step: number
  confirm: string
  tooLow: string
  tooHigh: string
  onSubmit: (value: number) => void
  onClose: () => void
}) {
  const id = useId()
  const [text, setText] = useState(initial === undefined ? '' : String(initial))
  const changed = useChanged(text)
  const [problem, setProblem] = useState<string>()
  const submit = (event: FormEvent) => {
    event.preventDefault()
    const value = Number(text.replace(',', '.'))
    if (!text.trim() || !Number.isFinite(value)) return setProblem('Type a number.')
    if (value < min) return setProblem(tooLow)
    if (value > max) return setProblem(tooHigh)
    onSubmit(value)
  }
  return (
    <Drawer
      title={title}
      onClose={onClose}
      unsaved={changed}
      variant="modal"
      className="dlr-dialog"
      footer={
        <>
          <DrawerCancel />
          <button type="submit" form={id} className="btn primary">{confirm}</button>
        </>
      }
    >
      <form id={id} className="dlr-number" onSubmit={submit} noValidate>
        <label className="dlr-number-label" htmlFor={`${id}-n`}>{label}</label>
        <span className="dlr-number-field">
          <TextInput
            id={`${id}-n`}
            type="number"
            inputMode="decimal"
            min={min}
            max={max}
            step={step}
            value={text}
            // eslint-disable-next-line jsx-a11y/no-autofocus -- the dialog exists to ask for this number
            autoFocus
            aria-invalid={problem ? true : undefined}
            aria-describedby={problem ? `${id}-e` : undefined}
            onChange={(e) => { setText(e.target.value); setProblem(undefined) }}
          />
          <span className="dlr-number-unit">{unit}</span>
        </span>
        {problem && <p id={`${id}-e`} className="form-error" role="alert">{problem}</p>}
      </form>
    </Drawer>
  )
}
