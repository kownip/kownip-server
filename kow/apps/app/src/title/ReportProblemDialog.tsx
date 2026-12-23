// Report a problem with a film, a series or an episode: the viewer picks what is wrong and adds a note, and moss keeps
// it as an issue on the admin's Issues page, with the title's files in its report.
import { useId, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import {
  ApiError, ChoiceList, ConfirmDialog, NOTE_MAX, WhatIsSent, describeError, issueKeys, issueSummaryKeys, issuesKeys, recentFailures,
  sendIssue, useAuth, useToast, useUnsaved, waitText, type Choice,
} from '@kow/shared'

export type ReportKind = 'movie' | 'series' | 'episode'

const FILE_PROBLEMS: Choice[] = [
  // No hints: at phone width a hint beside the label squeezes the label to a few letters.
  { value: 'playback', label: "It doesn't start or it stops" },
  { value: 'quality', label: 'The picture or sound is bad' },
  { value: 'audio', label: 'The audio is wrong or missing' },
  { value: 'subtitles', label: 'The subtitles are wrong or missing' },
  { value: 'details', label: 'The title, poster or details are wrong' },
  { value: 'other', label: 'Something else' },
]

const SERIES_PROBLEMS: Choice[] = [
  { value: 'missing', label: 'Episodes are missing' },
  { value: 'details', label: 'The title, poster or details are wrong' },
  { value: 'other', label: 'Something else' },
]

/** The problems a viewer can pick for a title of `kind`. */
export const problemsFor = (kind: ReportKind) => (kind === 'series' ? SERIES_PROBLEMS : FILE_PROBLEMS)

/** The recent failed requests in this tab, newest last: they can show why a title did not load or play. A 404 is left
    out: the app asks for many things that a user may not have yet (a preference, a saved position). */
function recentLines(): string[] {
  return recentFailures().filter((f) => f.status !== 404).slice(-5).map((f) => `failed request: ${f.at.toISOString()} ${f.method} ${f.path} ${f.status ?? '-'} ${f.code}${f.requestId ? ` ${f.requestId}` : ''}`)
}

/** The dialog that sends a problem with one title to the admin. `name` is how the viewer knows the title. */
export function ReportProblemDialog({ kind, id, name, onClose }: { kind: ReportKind; id: string; name: string; onClose: () => void }) {
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  const queries = useQueryClient()
  const toast = useToast()
  const choices = problemsFor(kind)
  const [problem, setProblem] = useState('')
  const [note, setNote] = useState('')
  const [pending, setPending] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const noteId = useId()
  const picked = choices.find((c) => c.value === problem)
  const { leave, question } = useUnsaved(note.trim() !== '' && !pending)
  // "Something else" says nothing on its own: it needs a note.
  const ready = !!picked && (problem !== 'other' || note.trim() !== '')

  const send = () => {
    if (!picked || !ready || pending) return
    setPending(true)
    setFailure(null)
    sendIssue({ itemId: id, note, message: picked.label, context: [`problem: ${picked.value}`, `${kind}: ${id}`, ...recentLines()] }).then(
      () => {
        for (const key of [issuesKeys.all, issueKeys.all, issueSummaryKeys.all]) void queries.invalidateQueries({ queryKey: key })
        toast(admin ? 'Saved as an issue.' : 'Sent to the admin.')
        onClose()
      },
      (err: unknown) => {
        setPending(false)
        if (err instanceof ApiError && err.code === 'rate_limited' && err.retryAfter) {
          setFailure(`You sent too many reports. Wait ${waitText(err.retryAfter)}, then try again.`)
        } else {
          const described = describeError(err, "Couldn't send the report")
          setFailure(`${described.title}. ${described.message}`)
        }
      },
    )
  }

  return (
    <ConfirmDialog
      title="Report a problem"
      layer="page"
      confirmLabel={admin ? 'Save' : 'Send'}
      confirmDisabled={!ready}
      pending={pending}
      pendingLabel={admin ? 'Saving…' : 'Sending…'}
      onConfirm={send}
      onCancel={() => leave(onClose)}
    >
      <div className="error-form">
        <p>
          {admin
            ? <>This saves a problem with <b>{name}</b> as an issue.</>
            : <>This tells the server admin about a problem with <b>{name}</b>.</>}
        </p>
        <ChoiceList label="What is wrong?" choices={choices} value={problem} onChange={setProblem} />
        <label className="error-note-field" htmlFor={noteId}>
          <span>{problem === 'other' ? 'Note' : 'Note (optional)'}</span>
          <textarea
            className="kow-input"
            id={noteId}
            value={note}
            maxLength={NOTE_MAX}
            rows={3}
            placeholder={problem === 'other' ? 'What is wrong?' : 'What did you see? When did it happen?'}
            onChange={(e) => setNote(e.target.value)}
          />
          <span className="error-count">{note.length} / {NOTE_MAX}</span>
        </label>
        <WhatIsSent>
          <li>The problem you picked and your note</li>
          <li>The title and its files</li>
          <li>The end of the server's log, with passwords and keys removed</li>
          <li>The page you are on and your browser</li>
        </WhatIsSent>
      </div>
      {failure && <p className="confirm-error" role="alert">{failure}</p>}
      {question}
    </ConfirmDialog>
  )
}
