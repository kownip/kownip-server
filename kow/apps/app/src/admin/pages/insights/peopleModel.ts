/* The People tab's list. moss searches, sorts and pages it: the tab sends `q`, `sort`, `limit` and `offset`, and the
   address holds them (`?tab=people&q=ada&sort=plays&page=2`). This file maps between the address, the table's columns and
   the call. */
import { pagesFor } from '../../components/pageCount'
import type { InsightsPeople, InsightsPeopleParams, InsightsPeopleSort } from '../../api/queries/insights'

export type Person = InsightsPeople['users'][number]

/** The orders moss offers. Each has one direction: names A to Z, the others most first. */
export const PEOPLE_SORTS: readonly InsightsPeopleSort[] = ['watch', 'plays', 'last_seen', 'name']
export const isPeopleSort = (v: string | null): v is InsightsPeopleSort => PEOPLE_SORTS.some((s) => s === v)
export const DEFAULT_PEOPLE_SORT: InsightsPeopleSort = 'watch'

/** The table column that shows each order. Not transcoded and Finished have none: moss cannot sort by them. */
export type PeopleColumnId = 'name' | 'plays' | 'watch' | 'direct' | 'finished' | 'top' | 'seen'
export const SORT_OF_COLUMN: Partial<Record<PeopleColumnId, InsightsPeopleSort>> = { name: 'name', plays: 'plays', watch: 'watch', seen: 'last_seen' }
export const COLUMN_OF_SORT: Record<InsightsPeopleSort, PeopleColumnId> = { name: 'name', plays: 'plays', watch: 'watch', last_seen: 'seen' }
export const sortDirection = (sort: InsightsPeopleSort): 'asc' | 'desc' => (sort === 'name' ? 'asc' : 'desc')

/** The people on one page of a list. */
export const PEOPLE_PAGE_SIZE = 25

/** The longest name search moss takes. */
export const PEOPLE_SEARCH_MAX = 200

/** The call's parameters for a search text, an order and a page (1-based, as the address has it). */
export function peopleParams(q: string, sort: InsightsPeopleSort, page: number): InsightsPeopleParams {
  const text = q.trim().slice(0, PEOPLE_SEARCH_MAX)
  return { ...(text ? { q: text } : {}), sort, limit: PEOPLE_PAGE_SIZE, offset: (Math.max(1, page) - 1) * PEOPLE_PAGE_SIZE }
}

export const pagesOf = (total: number) => pagesFor(total, PEOPLE_PAGE_SIZE)
