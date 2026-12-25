import { Link } from 'react-router'
import { EmptyState } from '@kow/shared'
import { AppShell } from './AppShell'

/** An address that names no page: an old link, or a typing error. The portal has its own (admin/pages/NotFound.tsx). */
export function NotFoundPage() {
  return (
    <AppShell>
      <EmptyState title="Not found" action={<Link className="btn" to="/">Go to Home</Link>}>There is no such page.</EmptyState>
    </AppShell>
  )
}
