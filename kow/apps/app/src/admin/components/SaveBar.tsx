import { LeaveGuard } from '@kow/shared'
import './SaveBar.css'

/** Discard and Save under a form of a page, with the refusal of the last save. While the form has changes that are not
    saved, leaving the page asks first. The bar shows only then; with `always` it stays, with its buttons off. */
export function SaveBar({ dirty, pending, error, always = false, onDiscard }: {
  dirty: boolean
  pending: boolean
  error?: string
  always?: boolean
  onDiscard: () => void
}) {
  const off = !dirty || pending
  return (
    <>
      {error && <p className="mform-error" role="alert">{error}</p>}
      {(dirty || always) && (
        <div className="save-bar">
          <button type="button" className="btn" disabled={off} onClick={onDiscard}>Discard</button>
          <button type="submit" className="btn primary" disabled={off}>{pending ? 'Saving…' : 'Save'}</button>
        </div>
      )}
      {!off && <LeaveGuard what="What you changed here is not saved." onDiscard={onDiscard} />}
    </>
  )
}
