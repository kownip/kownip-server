import { useContext, useEffect, useId, useState, type ReactNode } from 'react'
import { QueryClientContext } from '@tanstack/react-query'
import { useAuth } from '../api/auth'
import { copyText, describeError, downloadText, waitText, type ErrorDescription } from '../api/errors'
import { ApiError } from '../api/request'
import { issueKeys, issueSummaryKeys, issuesKeys } from '../api/queries/issues'
import { clientReport, getDiagnosticsReport, reportFileName, sendIssue } from '../api/report'
import { ConfirmDialog } from './ConfirmDialog'
import { Collapse, FoldToggle } from './Fold'
import './ErrorDialog.css'

/** The longest note the server takes. */
export const NOTE_MAX = 1000

/** "What is sent": folded until the user opens it. `children` are the list items. */
export function WhatIsSent({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="error-sent">
      <FoldToggle open={open} label="What is sent" onToggle={() => setOpen(!open)}>What is sent</FoldToggle>
      <Collapse open={open}><ul>{children}</ul></Collapse>
    </div>
  )
}

type View = 'details' | 'report' | 'send'

export interface ErrorDialogProps {
  error: ErrorDescription
  onClose: () => void
  /** Called with a short confirmation ("Sent to the admin.") after a send. */
  onDone?: (message: string) => void
}

/** The details of one error: what failed, its code and request id, the report, and Send to admin. An admin sees
    "Save as issue" and gets the server's log for the request in the report. */
export function ErrorDialog({ error, onClose, onDone }: ErrorDialogProps) {
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  const [view, setView] = useState<View>('details')
  const sendLabel = admin ? 'Save as issue' : 'Send to admin'
  const sendable = !!error.requestId || !!error.context?.length

  if (view === 'report') return <ReportView error={error} admin={admin} onBack={() => setView('details')} />
  if (view === 'send')
    return (
      <SendView
        error={error}
        admin={admin}
        label={sendLabel}
        onBack={() => setView('details')}
        onSent={(message) => {
          onDone?.(message)
          onClose()
        }}
      />
    )

  return (
    <ConfirmDialog
      title={error.title}
      layer="page"
      confirmLabel={sendLabel}
      confirmDisabled={!sendable}
      onConfirm={() => setView('send')}
      onCancel={onClose}
      cancelLabel="Close"
      actions={
        <button type="button" className="btn" onClick={() => setView('report')}>
          View report
        </button>
      }
    >
      <p>{error.message}</p>
      <dl className="error-facts">
        {error.code && (
          <>
            <dt>Code</dt>
            <dd><code>{error.code}</code></dd>
          </>
        )}
        {error.status !== undefined && (
          <>
            <dt>Status</dt>
            <dd>{error.status}</dd>
          </>
        )}
        {error.requestId && (
          <>
            <dt>Request id</dt>
            <dd><CopyId id={error.requestId} /></dd>
          </>
        )}
        <dt>Time</dt>
        <dd>{error.at.toLocaleString()}</dd>
      </dl>
      {!sendable && (
        <p className="error-note">
          The server did not give this error a request id, so it cannot be sent to the admin. View the report to copy
          or download it.
        </p>
      )}
    </ConfirmDialog>
  )
}

/** A request id in monospace that copies itself on click. */
function CopyId({ id }: { id: string }) {
  const [copied, setCopied] = useState<boolean | null>(null)
  return (
    <button
      type="button"
      className="error-id"
      title="Copy the request id"
      onClick={() => void copyText(id).then(setCopied)}
    >
      <code>{id}</code>
      <span className="error-id-state" aria-live="polite">
        {copied === true ? 'Copied' : copied === false ? 'Cannot copy' : 'Copy'}
      </span>
    </button>
  )
}

function ReportView({ error, admin, onBack }: { error: ErrorDescription; admin: boolean; onBack: () => void }) {
  const base = clientReport(error, { admin })
  const [server, setServer] = useState<{ status: 'idle' | 'loading' | 'done' | 'failed'; text?: string }>({
    status: admin && error.requestId ? 'loading' : 'idle',
  })
  const [note, setNote] = useState('')

  useEffect(() => {
    if (!admin || !error.requestId) return
    let live = true
    getDiagnosticsReport(error.requestId).then(
      (report) => live && setServer({ status: 'done', text: report.text }),
      () => live && setServer({ status: 'failed' }),
    )
    return () => {
      live = false
    }
  }, [admin, error.requestId])

  const text =
    server.status === 'done' && server.text
      ? `${base}\n${server.text}`
      : server.status === 'failed'
        ? `${base}\n(The server report could not be loaded.)\n`
        : base
  const ready = server.status !== 'loading'

  return (
    <ConfirmDialog
      title="Error report"
      layer="page"
      wide
      hideConfirm
      confirmLabel=""
      onConfirm={onBack}
      onCancel={onBack}
      cancelLabel="Back"
      actions={
        <>
          <button
            type="button"
            className="btn"
            disabled={!ready}
            onClick={() =>
              void copyText(text).then((ok) => setNote(ok ? 'Copied.' : "Can't copy on this page. Use Download."))
            }
          >
            Copy
          </button>
          <button
            type="button"
            className="btn"
            disabled={!ready}
            onClick={() => downloadText(reportFileName(error.requestId), text)}
          >
            Download
          </button>
        </>
      }
    >
      <p>Read the report before you share it. It has no passwords or keys.</p>
      {server.status === 'loading' && <p className="error-note">Loading the server log…</p>}
      <pre className="error-report">{text}</pre>
      <p className="error-note" aria-live="polite">{note}</p>
    </ConfirmDialog>
  )
}

function SendView({
  error,
  admin,
  label,
  onBack,
  onSent,
}: {
  error: ErrorDescription
  admin: boolean
  label: string
  onBack: () => void
  onSent: (message: string) => void
}) {
  const [note, setNote] = useState('')
  const [pending, setPending] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const noteId = useId()
  // Undefined under the outermost error boundary, which is outside the app's providers.
  const queries = useContext(QueryClientContext)

  const send = () => {
    if ((!error.requestId && !error.context?.length) || pending) return
    setPending(true)
    setFailure(null)
    sendIssue({ requestId: error.requestId, itemId: error.itemId, note, message: error.message, context: error.context }).then(
      (sent) => {
        setPending(false)
        // The admin portal lists the issues.
        for (const key of [issuesKeys.all, issueKeys.all, issueSummaryKeys.all]) void queries?.invalidateQueries({ queryKey: key })
        onSent(sent.updated ? 'Updated the issue for this error.' : admin ? 'Saved as an issue.' : 'Sent to the admin.')
      },
      (err: unknown) => {
        setPending(false)
        if (err instanceof ApiError && err.code === 'rate_limited' && err.retryAfter) {
          setFailure(`You sent too many errors. Wait ${waitText(err.retryAfter)}, then try again.`)
        } else {
          const described = describeError(err, "Couldn't send the error")
          setFailure(`${described.title}. ${described.message}`)
        }
      },
    )
  }

  return (
    <ConfirmDialog
      title={label}
      layer="page"
      confirmLabel={admin ? 'Save' : 'Send'}
      pending={pending}
      pendingLabel={admin ? 'Saving…' : 'Sending…'}
      onConfirm={send}
      onCancel={onBack}
    >
      <div className="error-form">
        <p>
          {admin
            ? 'This saves the error details and your note as an issue.'
            : 'This sends the error details and your note to the server admin.'}
        </p>
        <label className="error-note-field" htmlFor={noteId}>
          <span>Note (optional)</span>
          <textarea
            className="kow-input"
            id={noteId}
            value={note}
            maxLength={NOTE_MAX}
            rows={4}
            placeholder="What did you do before the error?"
            onChange={(e) => setNote(e.target.value)}
          />
          <span className="error-count">{note.length} / {NOTE_MAX}</span>
        </label>
        <WhatIsSent>
          {error.requestId ? (
            <>
              <li>The error: {error.code ?? 'no code'}, request id {error.requestId}</li>
              <li>The server's log for this request, with passwords and keys removed</li>
            </>
          ) : (
            <>
              <li>The error and what kownip knows about it (View report shows it)</li>
              <li>The end of the server's log, with passwords and keys removed</li>
            </>
          )}
          {error.itemId && <li>The title and its files</li>}
          <li>The page you were on and your browser</li>
          <li>Your note</li>
        </WhatIsSent>
      </div>
      {failure && <p className="confirm-error" role="alert">{failure}</p>}
    </ConfirmDialog>
  )
}
