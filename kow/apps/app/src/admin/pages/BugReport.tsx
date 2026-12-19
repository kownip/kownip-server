// One bug report: its messages with their screenshots, and a field to answer.
import { useEffect, useRef, useState } from 'react'
import { useParams } from 'react-router'
import { ApiError, Avatar, ConfirmDialog, EmptyState, ErrorPanel, PencilIcon, SkeletonBar, Surface, useAuth, useErrorToast, useNow, useToast } from '@kow/shared'
import { Composer } from '../../bug-reports/Composer'
import { draftKeeper } from '../../bug-reports/draft'
import { Shots } from '../../bug-reports/Shots'
import { MAX_TITLE, type BugContext, type BugMessage, type BugTicket } from '../../bug-reports/wire'
import { ticketImageUrl, useBugReport, useChangeBugReport, useDeleteBugReport, useKeepTicket } from '../../queries/bugReports'
import { browserName } from '../../title/playback'
import { Crumb } from '../components/Crumb'
import { AppLink, Link, useNavigate } from '../router'
import { when } from './librariesModel'
import '../components/ListPage.css'
import './pages.css'
import './BugReports.css'

const LIST = '/bug-reports'

/** Where the tester was. The whole user agent is the browser's tip. */
function Where({ context }: { context: BugContext }) {
  const browser = browserName(context.browser) || context.browser
  // Only a path of this app becomes a link: the browser of the sender wrote it.
  const page = /^\/(?!\/)/.test(context.page) ? <AppLink to={context.page}>{context.page}</AppLink> : context.page
  const facts = [
    page && <span key="page">On {page}</span>,
    context.version && <span key="version">kownip {context.version}</span>,
    context.window && <span key="window">{context.window}</span>,
    browser && <span key="browser" title={context.browser}>{browser}</span>,
  ].filter(Boolean)
  if (facts.length === 0) return null
  return <p className="bug-where">{facts.flatMap((fact, n) => (n === 0 ? [fact] : [' · ', fact]))}</p>
}

function Title({ ticket }: { ticket: BugTicket }) {
  const change = useChangeBugReport()
  const showError = useErrorToast()
  const [text, setText] = useState<string>()
  if (text === undefined) {
    return (
      <div className="bug-title">
        <h1>{ticket.title}</h1>
        <span className={`pill${ticket.status === 'open' ? ' warn' : ''}`}>{ticket.status === 'open' ? 'Open' : 'Done'}</span>
        <button type="button" className="icon-btn" aria-label="Change the title" title="Change the title" onClick={() => setText(ticket.title)}><PencilIcon /></button>
      </div>
    )
  }
  return (
    <div className="bug-title">
      <form onSubmit={(event) => {
        event.preventDefault()
        change.mutate({ id: ticket.id, title: text }, { onSuccess: () => setText(undefined), onError: (error) => showError(error, "Couldn't change the title") })
      }}>
        {/* The field takes the place of the button that was pressed, so the focus goes to it. */}
        <input className="kow-input" aria-label="Title" value={text} maxLength={MAX_TITLE} required ref={focusOnce} onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => { if (event.key === 'Escape') { event.stopPropagation(); event.preventDefault(); setText(undefined) } }} />
        <button type="button" className="btn" onClick={() => setText(undefined)}>Cancel</button>
        <button type="submit" className="btn primary" disabled={change.isPending || text.trim() === ''}>Save</button>
      </form>
    </div>
  )
}
const focusOnce = (field: HTMLInputElement | null) => field?.focus()

function Message({ message, ticket, now }: { message: BugMessage; ticket: string; now: Date }) {
  return (
    <li className="bug-message">
      <Avatar name={message.author.name} />
      <p className="bug-by"><b>{message.author.name}</b><time dateTime={message.at} title={new Date(message.at).toLocaleString()}>{when(message.at, now)}</time></p>
      <Surface variant="tile" className="bug-said">
        {message.text && <p>{message.text}</p>}
        <Shots shots={message.images.map((name) => ({ key: name, name, url: ticketImageUrl(ticket, name) }))} />
      </Surface>
    </li>
  )
}

function Reply({ userId, ticket }: { userId: string; ticket: BugTicket }) {
  const keeper = draftKeeper(userId, ticket.id)
  const toast = useToast()
  const keep = useKeepTicket()
  const latest = useRef({ toast, keep })
  useEffect(() => { latest.current = { toast, keep } })
  useEffect(() => keeper.onSent((answer) => {
    latest.current.keep(answer)
    latest.current.toast('Message sent.')
  }), [keeper])
  return <Composer keeper={keeper} label="Message" sendLabel="Send" placeholder="Add a message. You can paste screenshots here." />
}

export default function BugReport() {
  const { id = '' } = useParams()
  const { state } = useAuth()
  const navigate = useNavigate()
  const now = useNow()
  const toast = useToast()
  const showError = useErrorToast()
  const query = useBugReport(id)
  const change = useChangeBugReport()
  const remove = useDeleteBugReport()
  const [deleting, setDeleting] = useState(false)
  const ticket = query.data
  const open = ticket?.status === 'open'

  if (query.error instanceof ApiError && query.error.status === 404) {
    return (
      <div className="list-page bug-page">
        <div className="kow-page-title"><h1>Bug report</h1></div>
        <EmptyState className="empty" action={<Link className="btn" to={LIST}>Back to bug reports</Link>}>This bug report does not exist. It may have been deleted.</EmptyState>
      </div>
    )
  }
  return (
    <div className="list-page bug-page">
      <div className="kow-page-title">
        <div className="title-stack">
          <Crumb to={LIST}>Bug reports</Crumb>
          {ticket ? <Title ticket={ticket} /> : <h1>Bug report</h1>}
          {ticket && <p className="bug-where">#{ticket.number} · {ticket.reporter.name} · {new Date(ticket.created_at).toLocaleString()}</p>}
          {ticket && <Where context={ticket.context} />}
        </div>
        {ticket && (
          <div className="kow-page-actions bug-head-tools">
            <button type="button" className="btn" onClick={() => setDeleting(true)}>Delete</button>
            <button type="button" className="btn primary" disabled={change.isPending}
              onClick={() => change.mutate({ id, status: open ? 'done' : 'open' }, {
                onSuccess: () => toast(open ? 'Marked as done.' : 'Reopened.'),
                onError: (error) => showError(error, "Couldn't change the report"),
              })}>
              {open ? 'Mark done' : 'Reopen'}
            </button>
          </div>
        )}
      </div>

      {query.isError && !ticket && <ErrorPanel error={query.error} title="Couldn't load the bug report" onRetry={() => void query.refetch()} />}
      {query.isPending && <Surface className="bug-loading" role="status" aria-label="Loading the bug report"><SkeletonBar width="40%" /><SkeletonBar width="70%" /></Surface>}
      {ticket && (
        <>
          <ol className="bug-thread" aria-label="Messages">
            {ticket.messages.map((message) => <Message key={message.id} message={message} ticket={ticket.id} now={now} />)}
          </ol>
          {state.status === 'signedIn' && <Reply key={ticket.id} userId={state.user.id} ticket={ticket} />}
        </>
      )}

      {ticket && deleting && (
        <ConfirmDialog layer="page" tone="danger" title={`Delete bug report #${ticket.number}?`} confirmLabel="Delete" pendingLabel="Deleting…" pending={remove.isPending}
          onCancel={() => setDeleting(false)}
          onConfirm={() => remove.mutate(id, {
            onSuccess: () => { toast('Bug report deleted.'); navigate(LIST, { replace: true }) },
            onError: (error) => { setDeleting(false); showError(error, "Couldn't delete the bug report") },
          })}>
          <p>Its messages and images are deleted. This cannot be undone.</p>
        </ConfirmDialog>
      )}
    </div>
  )
}
