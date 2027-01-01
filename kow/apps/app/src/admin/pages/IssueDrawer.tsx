import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link as AppLink } from 'react-router'
import { Drawer, ErrorPanel, copyText, downloadText, reportFileName, useErrorToast } from '@kow/shared'
import { issueTitleQuery, useIssue, useSetIssueStatus, type Issue } from '../api/queries/issues'
import { Link } from '../router'
import { IssueStatusPill } from './IssueStatusPill'
import { momentSeconds } from '../dates'

/** One issue: who sent it, their note, and the report the server stored when it was sent. The report stays after the
    log rows it came from are purged. */
export function IssueDrawer({ id, onClose, onDelete }: { id: string; onClose: () => void; onDelete: (issue: Issue) => void }) {
  const issueQ = useIssue(id)
  const setStatus = useSetIssueStatus()
  const showError = useErrorToast()
  const [copied, setCopied] = useState('')
  const issue = issueQ.data
  const titlePath = useQuery(issueTitleQuery(issue?.item_id)).data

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
    <Drawer title={issue?.title ?? 'Issue'} onClose={onClose} footer={footer} className="issue-drawer">
      {issueQ.isError ? (
        <ErrorPanel error={issueQ.error} title="Couldn't load the issue" onRetry={() => void issueQ.refetch()} />
      ) : !issue ? (
        <p className="drawer-note" role="status">Loading the issue…</p>
      ) : (
        <>
          <section className="drawer-section">
            <dl className="facts">
              <div><dt>Status</dt><dd><IssueStatusPill status={issue.status} /></dd></div>
              <div><dt>Sent by</dt><dd>{issue.reporter_name}{issue.reporter_id === null && ' (user deleted)'}</dd></div>
              <div><dt>Sent</dt><dd>{momentSeconds(issue.created_at)}</dd></div>
              {issue.updated_at !== issue.created_at && (
                <div><dt>Changed</dt><dd>{momentSeconds(issue.updated_at)}</dd></div>
              )}
              <div><dt>Code</dt><dd className="mono">{issue.code}</dd></div>
              {issue.request_id && <div><dt>Request id</dt><dd className="mono">{issue.request_id}</dd></div>}
              {issue.resolved_at && <div><dt>Resolved</dt><dd>{momentSeconds(issue.resolved_at)}</dd></div>}
            </dl>
            <div className="issue-links">
              {issue.request_id && (
                <Link className="btn" to={`/logs?request_id=${encodeURIComponent(issue.request_id)}`}>View in Logs</Link>
              )}
              {issue.job_id && <Link className="btn" to={`/jobs/${encodeURIComponent(issue.job_id)}`}>Open job</Link>}
              {/* A path outside the portal: react-router's own link. */}
              {titlePath && <AppLink className="btn" to={titlePath}>Open title</AppLink>}
            </div>
          </section>
          {issue.note && (
            <section className="drawer-section">
              <h3>Note</h3>
              <p className="issue-note">{issue.note}</p>
            </section>
          )}
          <section className="drawer-section">
            <div className="issue-report-head">
              <h3>Report</h3>
              <button
                type="button"
                className="btn"
                onClick={() => void copyText(issue.report ?? '').then((ok) => setCopied(ok ? 'Copied.' : "Can't copy on this page. Use Download."))}
              >
                Copy
              </button>
              <button type="button" className="btn" onClick={() => downloadText(reportFileName(issue.request_id ?? issue.id), issue.report ?? '')}>
                Download
              </button>
            </div>
            <p className="drawer-note" aria-live="polite">{copied}</p>
            <pre className="issue-report">{issue.report}</pre>
          </section>
        </>
      )}
    </Drawer>
  )
}
