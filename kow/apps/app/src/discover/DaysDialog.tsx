import { useId, useState } from 'react'
import { ConfirmDialog, TextInput } from '@kow/shared'
import { daysOf } from './topics'
import './DaysDialog.css'

/** Asks for the first and the last day of a time of the person's own, and answers it as an era. `days` are those that are set now. */
export function DaysDialog({ days, onChoose, onClose }: { days: [first: string, last: string] | undefined; onChoose: (era: string) => void; onClose: () => void }) {
  const id = useId()
  const [first, setFirst] = useState(days?.[0] ?? '')
  const [last, setLast] = useState(days?.[1] ?? '')
  const era = `${first}..${last}`
  const wrong = first && last && !daysOf(era) ? (first > last ? 'The last day is before the first.' : 'Choose days from 1900 on.') : ''
  return (
    <ConfirmDialog layer="page" title="Custom Range" confirmLabel="Show" confirmDisabled={!daysOf(era)} onConfirm={() => onChoose(era)} onCancel={onClose}>
      <div className="dv-days">
        <div>
          <label htmlFor={`${id}-first`}>From</label>
          <div className="dv-day">
            <TextInput id={`${id}-first`} type="date" min="1900-01-01" max="2099-12-31" value={first} onChange={(e) => setFirst(e.target.value)} />
            {!first && <span className="dv-day-none" aria-hidden="true">Choose a day</span>}
          </div>
        </div>
        <div>
          <label htmlFor={`${id}-last`}>To</label>
          <div className="dv-day">
            <TextInput id={`${id}-last`} type="date" min="1900-01-01" max="2099-12-31" value={last} onChange={(e) => setLast(e.target.value)} />
            {!last && <span className="dv-day-none" aria-hidden="true">Choose a day</span>}
          </div>
        </div>
      </div>
      <p className="dv-days-wrong" role="status">{wrong}</p>
    </ConfirmDialog>
  )
}
