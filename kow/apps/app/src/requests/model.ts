// What the My Requests page shows, from the caller's request records (`GET /requests`). moss keeps one record for each
// season. Records that read the same are one entry, with the words of the page of its title (`requestGroups`), so that a
// request has the same words in both places.
import type { TitleRequest } from '../queries/requests'
import { STATE_TEXT, isOpenRequest, requestGroups, seasonsName, type RequestGroup } from '../search/requests'
import { notFoundLine } from '../title/acquisition'

/** One row: the records of one title in one library, in one state. */
export interface RequestEntry {
  /** The first record's id. */
  key: string
  metadataId: string
  kind: 'movie' | 'series'
  /** Null when the title is gone from the server. */
  title: string | null
  year: number | null
  posterUrl?: string
  /** The library's film or series, when the library has it. */
  titleId: string | null
  state: TitleRequest['state']
  /** What was asked for: "Movie", "Season 2", "Season 1, episodes 3 and 4". */
  scope: string
  /** The state in words, as on the page of its title. */
  text: string
  /** What the search found and when the next one is, or why the request ended. */
  detail: string
  /** When a record of it changed last. */
  changedAt: string
  /** The requests that Cancel takes; empty when it cannot be cancelled. */
  cancel: string[]
  /** It ended with nothing, and no later request took its place: it can be asked for again. */
  again: boolean
}

const listed = new Intl.ListFormat('en-GB')

/** What the records ask for, in words. */
export function scopeText(records: TitleRequest[]): string {
  if (records[0]?.kind === 'movie') return 'Movie'
  if (records.some((r) => r.season === null)) return 'All Seasons'
  const whole = records.filter((r) => r.episodes.length === 0).map((r) => r.season!)
  const parts = records.filter((r) => r.episodes.length > 0).sort((a, b) => a.season! - b.season!)
    .map((r) => `${seasonsName([r.season!])}, ${r.episodes.length === 1 ? 'episode' : 'episodes'} ${listed.format([...r.episodes].sort((a, b) => a - b).map(String))}`)
  return [...(whole.length > 0 ? [seasonsName(whole)] : []), ...parts].join(' · ')
}

/** The caller has a later answer for what `records` asked for: a request on its way, or one that was added. */
const replaced = (records: TitleRequest[], all: TitleRequest[]) =>
  all.some((r) => r.metadata_id === records[0]!.metadata_id && (isOpenRequest(r) || r.state === 'available')
    && records.some((mine) => mine.season === null || r.season === null || mine.season === r.season))

function detailOf(group: RequestGroup, now: number): string {
  const first = group.requests[0]!
  // With some episodes here, the state's own words have the reason and the next search.
  if (first.state === 'wanted' && !group.requests.some((r) => (r.episodes_covered ?? 0) > 0)) {
    if (group.requests.some((r) => r.searching)) return 'Searching Now'
    const next = group.requests.flatMap((r) => (r.next_search_at ? [r.next_search_at] : [])).sort()[0] ?? null
    return notFoundLine({ reason: first.reason, next_search_at: next }, now)
  }
  return first.state === 'declined' || first.state === 'cancelled' ? first.reason ?? '' : ''
}

const groupBy = <T,>(items: T[], keyOf: (item: T) => string): T[][] => {
  const groups = new Map<string, T[]>()
  for (const item of items) {
    const key = keyOf(item)
    const group = groups.get(key)
    if (group) group.push(item)
    else groups.set(key, [item])
  }
  return [...groups.values()]
}

/** The entries in two lists, the newest change first. `open`: still on their way; the open requests of a title are
    joined as on its card. `finished`: added, declined or cancelled; only seasons asked for together, with one reason, are
    joined, so an old request keeps its own row. */
export function requestEntries(requests: TitleRequest[], now = Date.now()): { open: RequestEntry[]; finished: RequestEntry[] } {
  const entries = (records: TitleRequest[], keyOf: (r: TitleRequest) => string) =>
    groupBy(records, keyOf).flatMap((list) => requestGroups(list, now)).map((group): RequestEntry => {
      const first = group.requests[0]!
      const closed = first.state === 'declined' || first.state === 'cancelled'
      return {
        key: first.id,
        metadataId: first.metadata_id,
        kind: first.kind === 'movie' ? 'movie' : 'series',
        title: first.title,
        year: first.year,
        posterUrl: group.requests.find((r) => r.poster_url)?.poster_url,
        titleId: first.title_id,
        state: first.state,
        scope: scopeText(group.requests),
        // How many episodes are here says nothing about a request that ended without them.
        text: closed ? STATE_TEXT[first.state] : group.state,
        detail: detailOf(group, now),
        changedAt: group.requests.map((r) => r.updated_at).sort().at(-1)!,
        cancel: group.cancel,
        again: closed && !!first.title && !replaced(group.requests, requests),
      }
    }).sort((a, b) => b.changedAt.localeCompare(a.changedAt))
  const title = (r: TitleRequest) => `${r.metadata_id} ${r.library_id}`
  return {
    open: entries(requests.filter(isOpenRequest), title),
    finished: entries(requests.filter((r) => !isOpenRequest(r)), (r) => `${title(r)} ${r.created_at} ${r.reason ?? ''}`),
  }
}
