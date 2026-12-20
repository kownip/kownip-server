import { ChevronIcon, usePhoneLayout } from '@kow/shared'
import { PageJump } from './PageJump'
import './Pagination.css'

/** Previous and next, and between them where you are, which also opens a page by its number. `page` starts at 1. */
export function Pagination({ label, page, pages, busy = false, onPage }: {
  label: string
  page: number
  pages: number
  busy?: boolean
  onPage: (page: number) => void
}) {
  // One page only: keep the pager's place ("Page 1 of 1") but drop the arrows, so choosing a bigger size doesn't change the layout.
  const single = pages <= 1
  // A phone: short words, equal widths, and "3 / 12" between them, named "Previous page" and "Next page" (the toolbar's
  // own page arrows, which a wide screen also shows, are gone there).
  const phone = usePhoneLayout()
  return (
    <nav className="pager" aria-label={label} aria-busy={busy}>
      {!single && (
        <button type="button" className="btn pager-prev" aria-label={phone ? 'Previous page' : undefined} disabled={page <= 1} onClick={() => onPage(page - 1)}>
          <ChevronIcon />{phone ? 'Prev' : 'Previous'}
        </button>
      )}
      <span className="pager-where" aria-live="polite"><PageJump page={page} pages={pages} onPage={onPage} short={phone} /></span>
      {!single && (
        <button type="button" className="btn pager-next" aria-label={phone ? 'Next page' : undefined} disabled={page >= pages} onClick={() => onPage(page + 1)}>
          <span>Next</span><ChevronIcon />
        </button>
      )}
    </nav>
  )
}

/** The small pager in a table's toolbar: the same as the one under the table, in reach from the top. */
export function LeadPager({ page, pages, onPage }: { page: number; pages: number; onPage: (page: number) => void }) {
  return (
    <span className="lead-pager">
      <button type="button" className="icon-btn lead-prev" aria-label="Previous page" disabled={page <= 1} onClick={() => onPage(page - 1)}><ChevronIcon /></button>
      <span className="lead-where" aria-live="polite"><PageJump page={page} pages={pages} onPage={onPage} short /></span>
      <button type="button" className="icon-btn lead-next" aria-label="Next page" disabled={page >= pages} onClick={() => onPage(page + 1)}><ChevronIcon /></button>
    </span>
  )
}
