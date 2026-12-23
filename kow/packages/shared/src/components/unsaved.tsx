import { useState, type ReactNode } from 'react'
import { ConfirmDialog } from './ConfirmDialog'
import { LeaveGuard } from './LeaveGuard'

const WHAT = 'What you changed here is not saved.'

/** Whether a form's values differ from the ones it opened with, so a change that is taken back counts as none. Give the
    values the form sends or holds, as plain data (they are compared as JSON), and not what only the look depends on. */
export function useChanged(values: unknown): boolean {
  const now = JSON.stringify(values)
  const [first] = useState(now)
  return now !== first
}

/** The question of a panel that holds changes nobody saved. `leave(go)` runs `go` at once when there are none, and else
    asks first. `question` goes inside the panel's own layer. While there are changes it also stands in the way of a
    link, another address and a reload (`LeaveGuard`). */
export function useUnsaved(unsaved: boolean): { leave: (go: () => void) => void; question: ReactNode } {
  const [go, setGo] = useState<(() => void) | null>(null)
  return {
    leave: (next) => { if (unsaved) setGo(() => next); else next() },
    question: (
      <>
        {unsaved && <LeaveGuard what={WHAT} onDiscard={() => undefined} />}
        {go && (
          <ConfirmDialog
            layer="page"
            title="Discard your changes?"
            confirmLabel="Discard"
            cancelLabel="Keep editing"
            tone="danger"
            onCancel={() => setGo(null)}
            onConfirm={() => { setGo(null); go() }}
          >
            {WHAT}
          </ConfirmDialog>
        )}
      </>
    ),
  }
}
