import { useMemo, useState } from 'react'
import { queryOptions, useQuery } from '@tanstack/react-query'
import { librariesQuery, type components } from '@kow/shared'
import type { Title } from './model'
import { readHomeCopy } from './homeCopy'
import { CONTINUE_ROW, orderRows, rowKey, type RowKey } from './rowOrder'
import { loadLibraryTitles, type Library } from '../queries/libraries'
import { homeCollectionsQuery, loadRow } from '../queries/rows'
import { continueQuery } from '../queries/titles'
import type { ContinueItem } from '../queries/titleCalls'

/** The moss rows Home shows, in order: the row id is the endpoint's, the name is what the shelf says. */
export const HOME_ROWS = [
  { id: 'just_added', name: 'Just added' },
  { id: 'top_rated', name: 'Top rated' },
] as const

const ROW_LIMIT = 20

/** A hue from the title text, so a title without a poster still gets a stable colour. */
function hueOf(text: string): number {
  let h = 0
  for (const ch of text) h = (h * 31 + ch.charCodeAt(0)) % 360
  return h
}

/** A moss title as the Home card draws it. The second line is its first two genres. */
export function toCard(t: components['schemas']['Title']): Title {
  const hue = hueOf(t.title)
  return {
    id: t.id,
    title: t.title,
    year: t.year,
    kind: t.kind,
    genres: t.genres,
    hue,
    meta: t.genres.slice(0, 2).join(', '),
    poster: t.poster_url,
    playable: t.playable,
    badges: { ...t.badges, content_rating: t.content_rating },
  }
}

export interface HomeRow {
  id: string
  name: string
  items: Title[]
  /** Where the shelf's "Browse all" card goes; a shelf without one has no such card. */
  to?: string
}

export type FixedRow = (typeof HOME_ROWS)[number]['id']

/** The titles of one of moss's rows. Every Home shelf asks for `looked_up`, so a new title waits for its first metadata
    lookup instead of showing as a bare file. The saved copy of the scope's first cards paints at once and is loaded again
    in the background. */
export const rowQuery = (scope: string, id: FixedRow) => queryOptions({
  queryKey: ['row', id],
  queryFn: async () => (await loadRow(id, { limit: ROW_LIMIT, looked_up: true }, 'low')).items.map(toCard),
  initialData: () => readHomeCopy(scope)?.fixed[id],
  initialDataUpdatedAt: 0,
  staleTime: 60_000,
})

export interface HomeRows {
  /** The rows that have titles, in the default order. */
  rows: HomeRow[]
  /** The rows that were asked for and are not here yet. */
  waiting: ReadonlySet<string>
  ready: boolean
}

/** moss `GET /api/v1/rows/{id}` for the rows that Home needs at once: the ones in `first` (they are at the top of the page),
    and with `hero` the first row that has titles, because the banner features it. A row that fails or is empty is left
    out, so Home never shows an empty shelf. */
export function useHomeRows(scope: string, first: ReadonlySet<string>, hero: boolean): HomeRows {
  const [added, rated] = HOME_ROWS
  const askAdded = hero || first.has(added.id)
  const justAdded = useQuery({ ...rowQuery(scope, added.id), enabled: askAdded })
  const askRated = first.has(rated.id) || (hero && !justAdded.isPending && !justAdded.data?.length)
  const topRated = useQuery({ ...rowQuery(scope, rated.id), enabled: askRated })
  const asked = [{ row: added, ask: askAdded, result: justAdded }, { row: rated, ask: askRated, result: topRated }].filter(({ ask }) => ask)
  const waiting = new Set<string>(asked.filter(({ result }) => result.isPending).map(({ row }) => row.id))
  return {
    rows: asked.flatMap(({ row, result }) => (result.data?.length ? [{ ...row, items: result.data }] : [])),
    waiting,
    ready: waiting.size === 0,
  }
}

/** The libraries the user may see, in moss's order. */
export function useLibraries(): Library[] {
  const res = useQuery({ ...librariesQuery(), select: (data) => data.items, staleTime: 60_000 })
  return res.data ?? []
}

/** A row of Home, before its titles are known. `row`: Continue watching and moss's rows (`HOME_ROWS`). */
export interface DeferredRow { id: string; name: string; kind: 'row' | 'library' | 'collection'; to?: string }

/** The key of a deferred shelf's titles. */
export const DEFERRED_ROW_KEY = ['home-deferred-row'] as const
export const deferredRowKey = (scope: string, row: Pick<DeferredRow, 'kind' | 'id'>) =>
  row.kind === 'row' ? ['row', row.id] : [...DEFERRED_ROW_KEY, scope, row.kind, row.id]
/** The cards of a row that the saved copy has. */
export const savedCards = (scope: string, row: Pick<DeferredRow, 'kind' | 'id'>) => {
  const copy = readHomeCopy(scope)
  return row.kind === 'row' ? copy?.fixed[row.id] : copy?.deferred[rowKey(row)]
}

/** The shelves Home draws after the fixed rows: the collections, then the libraries. */
export const shelvesOf = (collections: { id: string; name: string }[], libraries: { id: string; name: string }[]): DeferredRow[] => [
  ...collections.map((c): DeferredRow => ({ id: c.id, name: c.name, kind: 'collection' })),
  ...libraries.map((l): DeferredRow => ({ id: l.id, name: l.name, kind: 'library', to: `/library/${l.id}` })),
]

/** Discover shelves without fetching each shelf's titles until it approaches the viewport. Until moss has answered
    for the libraries and the collections, the saved copy's shelves stand in; its first answer replaces them. `ready` is
    false while neither is here. */
export function useDeferredRows(scope: string): { shelves: DeferredRow[]; ready: boolean } {
  const libraries = useQuery({ ...librariesQuery(), select: (data) => data.items, staleTime: 60_000 })
  const collections = useQuery(homeCollectionsQuery())
  const [saved] = useState(() => readHomeCopy(scope)?.shelves)
  const ready = !libraries.isPending && !collections.isPending
  if (saved && !ready) return { shelves: saved, ready: true }
  return { shelves: shelvesOf(collections.data?.items ?? [], libraries.data ?? []), ready }
}

/** Every row that Home can show, in the default order: Continue watching, moss's rows, the collections, the libraries. */
export const allRows = (shelves: readonly DeferredRow[]): DeferredRow[] => [
  { kind: 'row', id: 'continue', name: 'Continue watching' },
  ...HOME_ROWS.map((row): DeferredRow => ({ kind: 'row', ...row })),
  ...shelves,
]

/** How many rows at the top of Home load at once. The others load when they come near the window. */
export const FIRST_ROWS = 3

/** The rows of Home in the person's order. While `ready` is false the libraries and the collections are not known: the
    order then ends before the first row that cannot be named yet, so that no row is pushed down later. `first` has the
    ids of moss's rows that are at the top. */
export function orderedRows({ custom, shelves, ready, showContinue }: {
  custom?: readonly RowKey[]
  shelves: readonly DeferredRow[]
  ready: boolean
  showContinue: boolean
}): { rows: DeferredRow[]; first: ReadonlySet<string> } {
  const all = new Map(allRows(shelves).map((row) => [rowKey(row), row]))
  const order = orderRows(custom ?? [], [...all.keys()])
    .filter((key) => (all.has(key) ? key !== CONTINUE_ROW || showContinue : !ready))
  const end = order.findIndex((key) => !all.has(key))
  return {
    rows: (end < 0 ? order : order.slice(0, end)).map((key) => all.get(key)!),
    first: new Set(order.slice(0, FIRST_ROWS).flatMap((key) => { const row = all.get(key); return row?.kind === 'row' ? [row.id] : [] })),
  }
}

export async function fetchDeferredRow(row: DeferredRow, priority: RequestPriority): Promise<Title[]> {
  if (row.kind === 'row') return (await loadRow(row.id, { limit: ROW_LIMIT, looked_up: true }, priority)).items.map(toCard)
  const page = row.kind === 'library'
    ? await loadLibraryTitles(row.id, { limit: ROW_LIMIT, looked_up: true }, priority)
    : await loadRow('just_added', { limit: ROW_LIMIT, collection_id: row.id, looked_up: true }, priority)
  return page.items.slice(0, 8).map(toCard)
}

/** One continue-watching entry as a Home card, from moss's entry alone: a movie is its own card; an episode becomes its
    series, at that episode. */
export function resumeCard(c: ContinueItem): Title {
  const pos = c.duration_ms > 0 ? Math.min(1, c.position_ms / c.duration_ms) : 0
  const minutes = Math.max(1, Math.round((c.duration_ms - c.position_ms) / 60_000))
  const episode = c.kind === 'episode'
  const label = episode ? `${c.season_number ? `S${c.season_number} ` : ''}E${c.episode_number ?? ''}` : ''
  return {
    id: episode && c.series_id ? c.series_id : c.item_id,
    title: c.title,
    year: c.year || undefined,
    kind: episode ? 'series' : 'movie',
    genres: c.genres,
    hue: hueOf(c.title),
    meta: c.genres.slice(0, 2).join(', '),
    // The row is landscape and shows where the user is, so it takes the episode's still (a movie's backdrop) over the poster.
    poster: (episode ? c.still_url ?? c.backdrop_url : c.backdrop_url) ?? c.poster_url,
    playId: c.item_id,
    resume: { label, pos, at: c.position_ms, left: c.position_ms > 0 ? `${minutes} min left` : 'Next episode' },
    hero: { backdrop_url: c.backdrop_url, logo_url: c.logo_url, tagline: c.tagline, overview: c.overview },
  }
}

/** Continue watching from moss's one list. Until it answers, the cards of the saved copy stand in (marked `saved`); the
    answer then replaces them all at once, so a finished or removed entry leaves without a card flashing in its place. Home asks
    only when its row or its banner shows them. */
export function useContinueWatching(scope: string, asked: boolean): { items: Title[]; ready: boolean } {
  const [saved] = useState(() => readHomeCopy(scope)?.continue?.map((t): Title => ({ ...t, saved: true })))
  const list = useQuery({ ...continueQuery(), enabled: asked })
  const items = useMemo(() => (asked ? list.data?.items ?? [] : []).map(resumeCard), [asked, list.data])
  if (asked && saved && list.isPending) return { items: saved, ready: true }
  return { items, ready: !asked || !list.isPending }
}
