import { EmptyState, PageHeader } from '@kow/shared'
import { Link } from '../router'
import './pages.css'

/** An address inside the portal that names no page: an old link, or a typing error. */
export function NotFoundPage() {
  return (
    <div className="page-head">
      <PageHeader title="Not found" />
      <EmptyState className="empty" action={<Link className="btn" to="/dashboard">Go to the Dashboard</Link>}>
        There is no such page.
      </EmptyState>
    </div>
  )
}
