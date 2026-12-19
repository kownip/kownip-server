// What testers reported about kownip itself. Only in a build for testers (`__BUG_REPORTS__`); Issues is another page.
import { AddIcon, BugIcon, EmptyState, ErrorPanel, SkeletonBar, Surface, Switch, Tabs, tabPanelId, useAuth, useNow } from '@kow/shared'
import { useSearchParams } from 'react-router'
import { openReport, useBugButtonShown } from '../../bug-reports/openReport'
import type { BugStatus, BugSummary } from '../../bug-reports/wire'
import { ticketImageUrl, useBugReports } from '../../queries/bugReports'
import { Link } from '../router'
import { when } from './librariesModel'
import '../components/ListPage.css'
import './pages.css'
import './BugReports.css'

function Row({ ticket, now }: { ticket: BugSummary; now: Date }) {
  return (
    <li>
      <Link className="bug-row" to={`/bug-reports/${ticket.id}`}>
        <span className="bug-thumb" aria-hidden="true">
          {ticket.image ? <img src={ticketImageUrl(ticket.id, ticket.image)} alt="" loading="lazy" decoding="async" /> : <BugIcon />}
        </span>
        <span className="bug-name"><b>#{ticket.number}</b>{ticket.title}</span>
        <span className="bug-facts">
          {ticket.reporter.name} · <time dateTime={ticket.created_at} title={new Date(ticket.created_at).toLocaleString()}>{when(ticket.created_at, now)}</time>
          {ticket.messages > 1 && ` · ${ticket.messages} messages`}
          {ticket.context.page && ` · ${ticket.context.page}`}
        </span>
      </Link>
    </li>
  )
}

/** The switch that shows or hides the round bug button, for this user in this browser. */
function ButtonSwitch({ userId }: { userId: string }) {
  const [shown, setShown] = useBugButtonShown(userId)
  return <Switch label="Show bug button" checked={shown} onChange={setShown} />
}

export default function BugReports() {
  const { state } = useAuth()
  const now = useNow()
  const [params, setParams] = useSearchParams()
  const status: BugStatus = params.get('status') === 'done' ? 'done' : 'open'
  const list = useBugReports(status)
  const items = list.data?.items ?? []

  return (
    <div className="list-page bug-reports-page">
      <div className="kow-page-title">
        <h1>Bug reports</h1>
        <div className="kow-page-actions bug-head-tools">
          {state.status === 'signedIn' && <ButtonSwitch userId={state.user.id} />}
          <button type="button" className="btn primary" onClick={openReport}><AddIcon />New report</button>
        </div>
      </div>
      <Tabs
        label="Bug reports"
        tabs={[{ id: 'open', label: 'Open', count: list.data?.open }, { id: 'done', label: 'Done', count: list.data?.done }]}
        value={status}
        onChange={(id) => setParams(id === 'done' ? { status: 'done' } : {}, { replace: true })}
      />
      <div role="tabpanel" id={tabPanelId(status)} aria-label={status === 'open' ? 'Open' : 'Done'}>
        {list.isError && !list.data ? (
          <ErrorPanel error={list.error} title="Couldn't load the bug reports" onRetry={() => void list.refetch()} />
        ) : list.isPending ? (
          <Surface className="bug-loading" role="status" aria-label="Loading the bug reports"><SkeletonBar width="60%" /><SkeletonBar width="45%" /><SkeletonBar width="52%" /></Surface>
        ) : items.length === 0 ? (
          <EmptyState className="empty">{status === 'open' ? 'No open bug reports. When you find something wrong, press the bug button on that page.' : 'No report is done yet.'}</EmptyState>
        ) : (
          <Surface><ul className="bug-list" aria-label="Bug reports">{items.map((ticket) => <Row key={ticket.id} ticket={ticket} now={now} />)}</ul></Surface>
        )}
      </div>
    </div>
  )
}
