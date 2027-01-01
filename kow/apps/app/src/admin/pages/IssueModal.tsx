import { useId, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link as AppLink } from 'react-router'
import { CloneIcon, DownloadIcon, Drawer, ErrorPanel, copyText, downloadText, reportFileName, useErrorToast, usePhoneLayout, useToast } from '@kow/shared'
import { issueTitleQuery, useIssue, useSetIssueStatus, type Issue } from '../api/queries/issues'
import { LineTabs, lineTabIds } from '../components/LineTabs'
import { Link } from '../router'
import { IssueStatusPill } from './IssueStatusPill'
import { reportParts } from './issueReport'
import { momentSeconds } from '../dates'

/** One issue: who sent it, their note, and the report the server stored when it was sent. The report stays after the
    log rows it came from are purged. A centred modal; a bottom sheet on a phone. */
export function IssueModal({ id, onClose, onDelete }: { id: string; onClose: () => void; onDelete: (issue: Issue) => void }) {
  const issueQ = useIssue(id)
  const setStatus = useSetIssueStatus()
  const showError = useErrorToast()
  const phone = usePhoneLayout()
  const issue = issueQ.data

  const footer = issue && (
    <>
      <button type="button" className="btn drawer-foot-start" onClick={() => onDelete(issue)}>Delete</button>
      <button
        type="button"
        className="btn primary"
        disabled={setStatus.isPending}
        onClick={() =>
          setStatus.mutate(
            { id: issue.id, status: issue.status === 'open' ? 'resolved' : 'open' },
            { onError: (err) => showError(err, "Couldn't change the issue") },
          )
        }
      >
        {issue.status === 'open' ? 'Resolve' : 'Reopen'}
      </button>
    </>
  )

  return (
    <Drawer title={phone ? 'Issue' : issue?.title ?? 'Issue'} onClose={onClose} footer={footer} variant={phone ? 'bottom' : 'modal'} className="issue-modal">
      {issueQ.isError ? (
        <ErrorPanel error={issueQ.error} title="Couldn't load the issue" onRetry={() => void issueQ.refetch()} />
      ) : !issue ? (
        <p className="drawer-note" role="status">Loading the issue…</p>
      ) : (
        <>
          {/* The header of a phone sheet has one line, which would cut most of these titles. */}
          {phone && <h2 className="issue-title">{issue.title}</h2>}
          <IssueFacts issue={issue} />
          {issue.note && (
            <section className="issue-note" aria-label="Note">
              <h3>Note</h3>
              <p>{issue.note}</p>
            </section>
          )}
          <IssueReport report={issue.report ?? ''} fileName={reportFileName(issue.request_id ?? issue.id)} />
        </>
      )}
    </Drawer>
  )
}

function IssueFacts({ issue }: { issue: Issue }) {
  const titlePath = useQuery(issueTitleQuery(issue.item_id)).data
  // Resolving is a change too: it is told once.
  const changed = issue.updated_at !== issue.created_at && issue.updated_at !== issue.resolved_at
  return (
    <div className="issue-top">
      <dl className="issue-facts">
        <div><dt>Status</dt><dd><IssueStatusPill status={issue.status} /></dd></div>
        <div><dt>Sent By</dt><dd>{issue.reporter_name}{issue.reporter_id === null && ' (user deleted)'}</dd></div>
        <div><dt>Sent</dt><dd>{momentSeconds(issue.created_at)}</dd></div>
        {changed && <div><dt>Changed</dt><dd>{momentSeconds(issue.updated_at)}</dd></div>}
        {issue.resolved_at && <div><dt>Resolved</dt><dd>{momentSeconds(issue.resolved_at)}</dd></div>}
        <div><dt>Code</dt><dd className="mono">{issue.code}</dd></div>
        {issue.request_id && <div><dt>Request ID</dt><dd className="mono">{issue.request_id}</dd></div>}
      </dl>
      {(issue.request_id || issue.job_id || titlePath) && (
        <div className="issue-links">
          {/* A path outside the portal: react-router's own link. */}
          {titlePath && <AppLink className="btn" to={titlePath}>Open Title</AppLink>}
          {issue.request_id && (
            <Link className="btn" to={`/logs?request_id=${encodeURIComponent(issue.request_id)}`}>View in Logs</Link>
          )}
          {issue.job_id && <Link className="btn" to={`/jobs/${encodeURIComponent(issue.job_id)}`}>Open Job</Link>}
        </div>
      )}
    </div>
  )
}

/** The stored report, one tab for each part. Copy and Download take the whole report. */
function IssueReport({ report, fileName }: { report: string; fileName: string }) {
  const toast = useToast()
  const prefix = useId()
  const [open, setOpen] = useState('0')
  const parts = useMemo(() => reportParts(report), [report])
  const tabs = useMemo(() => parts.map((part, n) => ({ id: String(n), label: part.title })), [parts])
  const part = parts[Number(open)] ?? parts[0]!
  const ids = lineTabIds(prefix, open)
  const copy = () => void copyText(report).then((ok) => toast(ok ? 'Report copied.' : "Can't copy on this page. Use Download."))
  return (
    <section className="issue-report" aria-label="Report">
      <LineTabs label="Report" prefix={prefix} tabs={tabs} value={open} onChange={setOpen} end={(
        <>
          <button type="button" className="icon-btn" aria-label="Copy Report" title="Copy Report" onClick={copy}><CloneIcon /></button>
          <button type="button" className="icon-btn" aria-label="Download Report" title="Download Report" onClick={() => downloadText(fileName, report)}><DownloadIcon /></button>
        </>
      )} />
      <div className="issue-part" role="tabpanel" id={ids.panel} aria-labelledby={ids.tab}>
        {part.note && <p className="drawer-note">{part.note}</p>}
        {/* A new element for each part, so each one starts at its top. It scrolls, so the keyboard can reach it. */}
        {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- a scrolling region needs the focus to scroll with the keyboard */}
        <pre key={open} tabIndex={0}>{part.body}</pre>
      </div>
    </section>
  )
}
