import type { PillTone } from '@kow/shared'
import { type TitleRequest } from '../../api/queries/requests'

/** A request's state, in the stage names of the title page. `wanted` is "Not found yet" unless a search runs now
    (see `requestLabel`). */
export const STATE_LABEL: Record<TitleRequest['state'], string> = {
  pending: 'Waiting for Approval',
  wanted: 'Not Found Yet',
  grabbed: 'Downloading',
  available: 'Added',
  declined: 'Declined',
  cancelled: 'Cancelled',
}

/** A request's stage: "Searching" while a search runs now, else its state's name. */
export const requestLabel = (r: TitleRequest): string => (r.searching && r.state === 'wanted' ? 'Searching' : STATE_LABEL[r.state])

/** `The Movie (2021) · season 2 · episodes 1, 2`; the id when the title is gone. A series request with no season (moss
    splits it per season later) reads `· all seasons`. */
export function requestTitle(r: TitleRequest): string {
  const name = r.title ? `${r.title}${r.year ? ` (${r.year})` : ''}` : r.metadata_id
  const season = r.season != null ? ` · season ${r.season}` : r.kind === 'episode' ? ' · all seasons' : ''
  return `${name}${season}${r.episodes.length ? ` · episodes ${r.episodes.join(', ')}` : ''}`
}

/** The tone of a request's stage pill: a running search or download spins, a request that waits for the admin or has no
    release yet is a warning, an added one is positive and a declined one is negative. */
const STAGE_TONE: Record<string, PillTone> = {
  Searching: 'running',
  Downloading: 'running',
  'Not Found Yet': 'warning',
  'Waiting for Approval': 'warning',
  Added: 'positive',
  Declined: 'negative',
}

/** The tone of the pill of `requestLabel(r)`. */
export const requestTone = (r: TitleRequest): PillTone => STAGE_TONE[requestLabel(r)] ?? 'neutral'

/** What part of the title was asked for: `Film`, `Season 2`, `Season 2 · episodes 1, 2`, or `All seasons` for a series
    request with no season. */
export function requestScope(r: TitleRequest): string {
  if (r.kind === 'movie') return 'Movie'
  const season = r.season != null ? `Season ${r.season}` : 'All Seasons'
  return r.episodes.length ? `${season} · episodes ${r.episodes.join(', ')}` : season
}

/** How many of `items` are at each part of the way: waiting for the admin, in progress (`wanted`, `grabbed`), added
    and closed (declined, cancelled). The same groups as the Requests page's sections. */
export function requestCounts(items: readonly TitleRequest[]) {
  const count = (...states: TitleRequest['state'][]) => items.filter((r) => states.includes(r.state)).length
  return {
    waiting: count('pending'),
    progress: count('wanted', 'grabbed'),
    downloading: count('grabbed'),
    added: count('available'),
    declined: count('declined'),
    cancelled: count('cancelled'),
  }
}
