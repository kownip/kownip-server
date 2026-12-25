// What a frame of the event stream makes old, and when it is read again.
import type { Query, QueryClient, QueryKey } from '@tanstack/react-query'
import { jobKeys, jobsKeys, jobTaskKeys, libraryKeys, taskKeys, titleMetadataKeys } from '@kow/shared'
import { DEFERRED_ROW_KEY } from '../home/useHomeRows'
import { calendarKeys } from '../queries/calendar'
import { myRequestsQuery, requestOptionsQuery } from '../queries/requests'
import { homeCollectionsQuery } from '../queries/rows'
import { searchKeys } from '../queries/search'
import { WATCH_PARTY_KEYS } from '../queries/watchParty'
import { continueKeys, episodeKeys, oneLibraryKeys, progressKeys, seriesEpisodesKeys, seriesProgressKeys, titleKeys } from '../queries/titles'
import type { ChangeKind } from './frames'

/** The shortest time between two refetches of the queries of one kind. A busy scan changes each job about once a second. */
export const THROTTLE_MS = 2_000
/** The same for `library`: a metadata fill-in sends changes for minutes, and each one reads whole pages again. */
export const LIBRARY_THROTTLE_MS = 5_000

const throttleOf = (kind: ChangeKind) => (kind === 'library' ? LIBRARY_THROTTLE_MS : THROTTLE_MS)

/** The kind whose changes make the answer under `key` old, and its row (`id`); no `id`: any change of the kind. `also`: more
    kinds of which any change does the same. Null: the stream does not cover the answer, so its page keeps polling. Grab and request keys are the portal's (`acquisitionKeys`),
    which the viewer cannot import; a test keeps them equal, and another does so for the names of the viewer's keys. */
export function coveredBy(key: QueryKey): { kind: ChangeKind; id?: string; also?: readonly ChangeKind[] } | null {
  const [head, a, b] = key
  const row = (kind: ChangeKind, id: unknown) => (typeof id === 'string' ? { kind, id } : null)
  switch (head) {
    case jobsKeys.all[0]: return { kind: 'job' }
    case jobKeys.all[0]: return row('job', a)
    case jobTaskKeys.all[0]: return row('job', a)
    // A task's changes come as changes of its job, and its key does not name the job.
    case taskKeys.all[0]: return { kind: 'job' }
    case 'grabs': return a === 'one' ? row('grab', b) : { kind: 'grab' }
    case 'download-queue': return { kind: 'grab' }
    case 'download-history': return { kind: 'grab' }
    case 'title-requests': return a === 'one' ? row('request', b) : { kind: 'request' }
    // The caller's requests, and what others have asked for. How many episodes a request has, and the title that holds
    // it, change with the library.
    case myRequestsQuery().queryKey[0]: return { kind: 'request', also: ['asked', 'library'] }
    // Home, search, progress and library views, and the monitored flags of a series (a request and the first guide fill
    // set them). A library or access change makes them old.
    case libraryKeys.all[0]:
    case searchKeys.all[0]:
    case 'search-online':
    case titleMetadataKeys.all[0]:
    case 'title-details':
    case 'title-acquisition':
    case requestOptionsQuery('').queryKey[0]: // the libraries a request can go into
    case 'series-monitoring':
    case 'files':
    case 'row':
    case DEFERRED_ROW_KEY[0]:
    case 'home-hero-ready':
    case 'home-hero-art':
    case homeCollectionsQuery().queryKey[0]:
    case progressKeys.all[0]:
    case seriesProgressKeys.all[0]:
    case episodeKeys.all[0]:
    case seriesEpisodesKeys.all[0]: return { kind: 'library' }
    // The same list on every device of the user: another device can play a title, or take it off.
    case continueKeys.all[0]: return { kind: 'library', also: ['progress'] }
    // A title's pages. The player reads a series' name under this key: nothing there needs to be read again.
    case titleKeys.all[0]: return b === 'series' ? null : { kind: 'library' }
    // Its series are the user's own list, and its episodes are the library's: their dates and files change there.
    case calendarKeys.all[0]: return { kind: 'calendar', also: ['library'] }
    case WATCH_PARTY_KEYS.list[0]: return { kind: 'watch_party' }
    case oneLibraryKeys.all[0]:
    case 'more-titles':
    case 'library-recent':
    case 'library-all':
    case 'library-genres':
    case 'library-collections': return row('library', a)
    default: return null
  }
}

/** What one kind owes. Fetches are counted in the order they start; an answer whose fetch started after a frame came is
    newer than the change that frame tells of, so it is not read again. */
interface Owed {
  /** A change came: every list of the kind, and the rows in `ids`, fetched at or before `seq`. */
  lists: boolean
  ids: Set<string>
  seq: number
  /** A `reset`: every answer of the kind fetched at or before this count. */
  resetBefore: number | null
}

/** Turns frames into query invalidations on `client`, at most once per throttle time for each kind. A query that
    is fetching is not canceled: it is read again once that fetch ended, at the next turn. */
export class StreamRefresher {
  private count = 0
  private readonly started = new WeakMap<Query, number>()
  private connectedAt = 0
  private owed = new Map<ChangeKind, Owed>()
  private readonly lastFlush = new Map<ChangeKind, number>()
  private readonly timers = new Map<ChangeKind, ReturnType<typeof setTimeout>>()
  private readonly unsubscribe: () => void

  /** `kinds`: the kinds this user hears (a user who is not an administrator does not hear `job` and `grab`). */
  constructor(private readonly client: QueryClient, private readonly kinds: readonly ChangeKind[], private readonly now = () => Date.now()) {
    this.unsubscribe = client.getQueryCache().subscribe((event) => {
      if (event.type === 'updated' && event.action.type === 'fetch') this.started.set(event.query, ++this.count)
    })
  }

  /** A socket is about to open. Its `reset {connected}` covers what was fetched before now. */
  connecting(): void {
    this.connectedAt = this.count
  }

  reset(reason: 'connected' | 'overflow'): void {
    // After an overflow, changes were lost at any time since the socket opened: everything fetched until now is old.
    const before = reason === 'connected' ? this.connectedAt : this.count
    for (const kind of this.kinds) {
      const owed = this.owedFor(kind)
      owed.resetBefore = Math.max(owed.resetBefore ?? 0, before)
      this.schedule(kind)
    }
  }

  change(kind: ChangeKind, ids: readonly string[]): void {
    if (!this.kinds.includes(kind)) return
    const owed = this.owedFor(kind)
    owed.lists = true
    for (const id of ids) owed.ids.add(id)
    owed.seq = this.count
    this.schedule(kind)
  }

  stop(): void {
    this.timers.forEach((timer) => clearTimeout(timer))
    this.timers.clear()
    this.owed.clear()
    this.unsubscribe()
  }

  private owedFor(kind: ChangeKind): Owed {
    let owed = this.owed.get(kind)
    if (!owed) {
      owed = { lists: false, ids: new Set(), seq: 0, resetBefore: null }
      this.owed.set(kind, owed)
    }
    return owed
  }

  private schedule(kind: ChangeKind): void {
    if (this.timers.has(kind)) return
    const wait = (this.lastFlush.get(kind) ?? -Infinity) + throttleOf(kind) - this.now()
    if (wait <= 0) this.flush(kind)
    else this.timers.set(kind, setTimeout(() => this.flush(kind), wait))
  }

  private isOld(query: Query, kind: ChangeKind): boolean {
    const covered = coveredBy(query.queryKey)
    const owed = this.owed.get(kind)
    if (!covered || !owed || (covered.kind !== kind && !covered.also?.includes(kind))) return false
    const fetched = this.started.get(query) ?? 0
    if (owed.resetBefore !== null && fetched <= owed.resetBefore) return true
    const named = covered.kind !== kind || covered.id === undefined ? owed.lists : owed.ids.has(covered.id)
    return named && fetched <= owed.seq
  }

  private flush(kind: ChangeKind): void {
    this.timers.delete(kind)
    this.lastFlush.set(kind, this.now())
    let busy = false
    void this.client.invalidateQueries({
      predicate: (query) => {
        if (!this.isOld(query, kind)) return false
        if (query.state.fetchStatus !== 'fetching') return true
        busy = true
        return false
      },
    })
    // Each query that was read again now has a later fetch, so keeping what is owed reads only the busy ones next time.
    if (busy) this.schedule(kind)
    else this.owed.delete(kind)
  }
}
