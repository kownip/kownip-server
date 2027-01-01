import { useState } from 'react'
import { Menu, type MenuEntry } from '@kow/shared'

/** The sizes a table's page can have, under its pager. */
export const PAGE_SIZES = [10, 25, 50, 100, 'all'] as const
export type PageSize = (typeof PAGE_SIZES)[number]

/** A table's page size, for the `pageSize` of DataTable (undefined: every row, no pager). */
export const rowsPerPage = (size: PageSize) => (size === 'all' ? undefined : size)

/** The page size a table starts with, and a setter. Kept while the page is open, like the other tables' sizes. */
export const usePageSize = (initial: PageSize) => useState<PageSize>(initial)

/** The "50 per page" menu beside a pager: `noun` names the rows (`Downloads per page`), `sizes` the choices (a list the
    server pages has no Unlimited). */
export function PageSizeMenu<S extends number | 'all' = PageSize>({ noun, size, sizes, onChange }: { noun: string; size: S; sizes?: readonly S[]; onChange: (size: S) => void }) {
  const items: MenuEntry[] = (sizes ?? PAGE_SIZES as readonly (number | 'all')[] as readonly S[]).map((each) => ({
    label: each === 'all' ? 'Unlimited' : `${each} per Page`,
    checked: each === size,
    onSelect: () => onChange(each),
  }))
  return (
    <Menu label={`${noun} per Page`} triggerClassName="pager-size" triggerTitle={`${noun} per page`} selection="single" items={items}>
      {size === 'all' ? 'Unlimited' : `${size} per Page`}
    </Menu>
  )
}
