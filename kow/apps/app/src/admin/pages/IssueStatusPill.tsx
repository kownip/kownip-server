import type { IssueStatus } from '../api/queries/issues'

export function IssueStatusPill({ status }: { status: IssueStatus }) {
  return <span className={`pill${status === 'open' ? ' warn' : ''}`}>{status === 'open' ? 'Open' : 'Resolved'}</span>
}
