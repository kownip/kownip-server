// Delete a title at once: it leaves every list (query cache and the stored Home rows) before moss answers. If moss
// refuses, the lists are put back and a toast says why.
import type { Query, QueryClient, QueryKey } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import type { ToastOptions } from '@kow/shared'
import { dropCachedTitle } from '../home/homeCopy'
import { filesNotDeleted, refusalText } from './titleAdmin'
import { deleteTitle, type TitleRef } from '../queries/titleAdmin'

/** Titles deleted here whose delete moss has not refused. Home's hero and the search page's card skip them. */
const dropped = new Set<string>()
export const isDropped = (titleId: string) => dropped.has(titleId)

type Entry = Record<string, unknown>
const isEntry = (v: unknown): v is Entry => !!v && typeof v === 'object' && !Array.isArray(v)

/** A list entry that is the title, or belongs to it: a card or hit (`id`), a continue-watching entry of the movie
    (`item_id`) or of one of the series' episodes (`series_id`, or an episode a cached card of the title plays). */
const belongs = (v: unknown, titleId: string, plays: Set<unknown>) =>
  isEntry(v) && (v.id === titleId || v.item_id === titleId || v.series_id === titleId || (v.item_id !== undefined && plays.has(v.item_id)))

/** The list without the title's entries, or the same value when nothing changes. Only arrays of objects are filtered: a
    top-level array, an `items` array, the `items` of each page of an infinite query, and the `library_items` of a
    provider record (which say that a library holds the title). Never changes in place. */
function withoutTitle(data: unknown, titleId: string, plays: Set<unknown>): unknown {
  if (Array.isArray(data)) {
    if (!data.some(isEntry)) return data
    const kept = data.filter((v) => !belongs(v, titleId, plays))
    return kept.length === data.length ? data : kept
  }
  if (!isEntry(data)) return data
  if (Array.isArray(data.items)) {
    const items = withoutTitle(data.items, titleId, plays)
    return items === data.items ? data : { ...data, items }
  }
  if (Array.isArray(data.library_items)) {
    const items = withoutTitle(data.library_items, titleId, plays)
    return items === data.library_items ? data : { ...data, library_items: items }
  }
  if (Array.isArray(data.pages)) {
    const pages = data.pages.map((page) => withoutTitle(page, titleId, plays))
    return pages.every((page, i) => page === (data.pages as unknown[])[i]) ? data : { ...data, pages }
  }
  return data
}

/** A query key that names the title: the title's own queries (detail, files, history, hero art), which 404 once it is
    deleted. */
export const keyNamesTitle = (key: QueryKey, titleId: string) =>
  key.some((part) => part === titleId || (isEntry(part) && Object.values(part).includes(titleId)))

/** A query that is the title's own: its key names the title, or its data is the title itself (a Continue Watching card,
    whose key names the episode). */
const ownQuery = (query: Query, titleId: string) =>
  keyNamesTitle(query.queryKey, titleId) || (isEntry(query.state.data) && query.state.data.id === titleId)

/** Drops the title from every cached list and from the stored Home rows. Returns a function that puts them back. */
export function dropTitleFromCache(client: QueryClient, titleId: string): () => void {
  const before: Array<[QueryKey, unknown]> = []
  const queries = client.getQueryCache().getAll()
  // The items the title's cached cards play (a Continue Watching card of a series plays an episode).
  const plays = new Set(queries.flatMap((query) => isEntry(query.state.data) && query.state.data.id === titleId && query.state.data.playId !== undefined ? [query.state.data.playId] : []))
  for (const query of queries) {
    if (query.state.data === undefined || ownQuery(query, titleId)) continue
    const next = withoutTitle(query.state.data, titleId, plays)
    if (next === query.state.data) continue
    before.push([query.queryKey, query.state.data])
    client.setQueryData(query.queryKey, next)
  }
  const restoreRows = dropCachedTitle(titleId)
  return () => {
    for (const [key, data] of before) client.setQueryData(key, data)
    restoreRows()
  }
}

type Toast = (message: ReactNode, options?: ToastOptions) => void

/** Deletes the title in moss with the lists already updated. Does not need the dialog or the title page to stay open:
    `toast` must be a lasting toast's `show`, so the refusal shows on the page under them. */
export async function deleteTitleNow(client: QueryClient, title: TitleRef, opts: { deleteFiles: boolean; exclude: boolean }, toast: Toast) {
  dropped.add(title.id)
  const restore = dropTitleFromCache(client, title.id)
  try {
    await deleteTitle(title, opts)
  } catch (err) {
    dropped.delete(title.id)
    restore()
    void client.invalidateQueries()
    const files = filesNotDeleted(err).length > 0
    const fallback = `Couldn't delete "${title.title}".`
    const reason = refusalText(err, fallback)
    toast(files ? `Some files could not be deleted, so "${title.title}" is kept. Delete again to finish.` : reason === fallback ? fallback : `${fallback} ${reason}`, { lasting: true })
    return
  }
  // The title's own queries would 404: drop them, then load again the lists on show now.
  client.removeQueries({ predicate: (query) => ownQuery(query, title.id) })
  void client.invalidateQueries()
}
