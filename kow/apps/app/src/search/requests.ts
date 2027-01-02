// The request mutation of the page of a title and the Request dialog, the body the dialog sends, and the text for
// moss's refusals.
import { useIsMutating, useMutation, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router'
import { ApiError, getConfig, titleMetadataKeys, useAcquisition, useAuth, useToast, type SearchHit } from '@kow/shared'
import { createRequest, myRequestsQuery, type CreateAnswer, type RequestBody, type RequestList, type RequestOptions, type TitleRequest, type TitleRequestCreated } from '../queries/requests'
import { episodesLine, refreshAcquisition, until } from '../title/acquisition'
import { refusalText } from '../title/titleAdmin'

export type Monitor = RequestBody['monitor'] & string

/** The key of the request mutation for one title. Every request button for the title is disabled while one runs. */
export const createRequestKey = (metadataId: string) => ['create-request', metadataId] as const

/** Whether a search hit is a film or series: it opens the title's page, whether a library holds it or not.
    Any other hit opens its page. */
export const hasInfo = (hit: SearchHit) => hit.kind === 'movie' || hit.kind === 'series'

/** Whether a search hit is a film or series that no library holds. */
export const requestable = (hit: SearchHit) => !!hit.discovery && hasInfo(hit)

/** Why the caller cannot request the title: GET /requests/options lists no library of its kind for them. moss lists
    every library for an administrator, so for one the server has none. null when a library is listed, and while there
    is no answer: moss then judges the request. */
export function useNoLibraryReason(options: RequestOptions | undefined): string | null {
  const { state } = useAuth()
  if (!options || options.libraries.length > 0) return null
  return noLibraryText(options.kind === 'series' ? 'series' : 'movies', state.status === 'signedIn' && state.user.is_admin)
}

/** The words for [`useNoLibraryReason`], also for the pages that read the libraries themselves. */
export function noLibraryText(what: 'movies' | 'series' | 'any', admin: boolean): string {
  const library = what === 'any' ? 'library' : `library for ${what}`
  return admin
    ? `This server has no ${library}. Add one in the admin portal, under Libraries.`
    : `You have no ${library}. Ask an administrator for access.`
}

/* ---- the state of a title ----
   One model for the card, the Request dialog and the search rows, from moss's answers: the caller's requests and what
   others asked for (GET /requests), the libraries with their seasons (GET /requests/options) and whether a library row
   has something to play (GET /metadata/{id}). */

/** The states of a request that is still on its way. */
const OPEN: ReadonlySet<TitleRequest['state']> = new Set(['pending', 'wanted', 'grabbed'])

export const isOpenRequest = (r: TitleRequest) => OPEN.has(r.state)

/** The caller's open requests for the title. */
export const openRequests = (requests: TitleRequest[] | undefined, metadataId: string): TitleRequest[] =>
  requests?.filter((r) => r.metadata_id === metadataId && OPEN.has(r.state)) ?? []

/** Whether anybody has asked for the title: the caller, or another user in a library the caller can see. */
export const isRequested = (data: RequestList | undefined, metadataId: string) =>
  openRequests(data?.items, metadataId).length > 0 || !!data?.others?.some((o) => o.metadata_id === metadataId)

/** `hits` with "Requested" in the line of a title somebody asked for, in place of moss's "Not in your libraries".
    One call serves the whole list. */
export function useMarkRequested<T extends SearchHit>(hits: T[]): Array<T & { requested?: boolean }> {
  const acquisition = useAcquisition()
  const { data } = useQuery({ ...myRequestsQuery(), enabled: acquisition && hits.some((h) => h.discovery) })
  return hits.map((h) => (h.discovery && isRequested(data, h.id) ? { ...h, requested: true, subtitle: [h.year, 'Requested'].filter(Boolean).join(' · ') } : h))
}

/** "Season 2", "Seasons 1–3 and 5", "Specials and Season 1". */
export function seasonsName(numbers: number[]): string {
  const sorted = [...new Set(numbers)].sort((a, b) => a - b)
  const runs: Array<[number, number]> = []
  for (const n of sorted.filter((n) => n > 0)) {
    const last = runs.at(-1)
    if (last && n === last[1] + 1) last[1] = n
    else runs.push([n, n])
  }
  const parts = runs.flatMap(([from, to]) => (to - from < 2 ? [...new Set([from, to])].map(String) : [`${from}–${to}`]))
  const list = (items: string[]) => (items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)!}`)
  const named = parts.length === 0 ? '' : `${sorted.filter((n) => n > 0).length === 1 ? 'Season' : 'Seasons'} ${list(parts)}`
  return [sorted.includes(0) ? 'Specials' : '', named].filter(Boolean).join(' and ')
}

/** Open requests of the caller that read the same, said once. Cancel takes all of them. */
export type RequestGroup = {
  key: string
  /** The seasons, by name; null for a film, or a request for every season. */
  seasons: string | null
  /** The seasons and the state, in one line. */
  text: string
  /** The state alone. */
  state: string
  requests: TitleRequest[]
  /** The requests that Cancel takes; empty once a release is found. */
  cancel: string[]
}

/** `reasons`: the view shows why each one is not found yet beside the state (My Requests), so two with another reason stay
    apart. Without it only the words of `text` count. */
export function requestGroups(requests: TitleRequest[], now = Date.now(), { reasons = true } = {}): RequestGroup[] {
  const groups = new Map<string, TitleRequest[]>()
  for (const r of requests) {
    const key = `${r.state} ${r.season === null ? 'all' : 'some'} ${r.state === 'wanted' && (reasons || (r.episodes_covered ?? 0) > 0) ? r.reason ?? '' : ''}`
    groups.set(key, [...(groups.get(key) ?? []), r])
  }
  return [...groups].map(([key, list]) => {
    const seasons = list.flatMap((r) => (r.season === null ? [] : [r.season]))
    const sum = (field: 'episodes_total' | 'episodes_covered') =>
      list.every((r) => r[field] === null) ? null : list.reduce((n, r) => n + (r[field] ?? 0), 0)
    const next = list.flatMap((r) => (r.next_search_at ? [r.next_search_at] : [])).sort()[0] ?? null
    const name = seasons.length === 0 ? null : seasonsName(seasons)
    const text = requestStateText({ ...list[0]!, episodes_total: sum('episodes_total'), episodes_covered: sum('episodes_covered'), next_search_at: next }, now)
    return {
      key,
      seasons: name,
      text: name ? `${name} requested. ${text.replace(/^Requested\. /, '')}` : text,
      state: text,
      requests: list,
      cancel: list.filter((r) => r.state === 'pending' || r.state === 'wanted').map((r) => r.id),
    }
  })
}

/** What can no longer be asked for in one library: `requested` by someone, or `complete` there already (a series).
    `all`: nothing is left. The specials are asked for on their own, so they do not count. */
export type Taken = { all: boolean; requested: Set<number>; complete: Set<number> }

export function takenIn(data: RequestList | undefined, metadataId: string, libraryId: string | null, series: boolean,
  seasons: Array<{ number: number; episode_count: number; available_count: number }>): Taken {
  const asked = [
    ...openRequests(data?.items, metadataId).filter((r) => r.library_id === libraryId && r.episodes.length === 0),
    ...(data?.others ?? []).filter((o) => o.metadata_id === metadataId && o.library_id === libraryId),
  ]
  if (!series) return { all: asked.length > 0, requested: new Set(), complete: new Set() }
  const regular = seasons.map((s) => s.number).filter((n) => n > 0)
  // A request with no season stands for every season.
  const every = asked.some((r) => r.season === null)
  const requested = new Set(every ? regular : asked.flatMap((r) => (r.season === null ? [] : [r.season])))
  const complete = new Set(seasons.filter((s) => s.episode_count > 0 && s.available_count >= s.episode_count).map((s) => s.number))
  return { all: every || (regular.length > 0 && regular.every((n) => requested.has(n) || complete.has(n))), requested, complete }
}

/** What the window can ask for. `new`: nothing is asked for or here, so Request and the dialog. `more`: some is, so
    only the dialog, which leaves that out. */
export type Offer = 'new' | 'more' | 'none'

export function requestOffer({ data, metadataId, series, options, playable }: {
  data: RequestList | undefined
  metadataId: string
  series: boolean
  options: RequestOptions | undefined
  /** A library row of the title has something to play. */
  playable: boolean
}): { offer: Offer; others: string | null } {
  const theirs = data?.others?.filter((o) => o.metadata_id === metadataId) ?? []
  // Without the options (the call failed, or is slow) the libraries are the ones the requests name.
  const libraries = options?.libraries
    ?? [...new Set([...theirs, ...openRequests(data?.items, metadataId)].map((r) => r.library_id))].map((id) => ({ id, seasons: [] }))
  const taken = libraries.map((l) => takenIn(data, metadataId, l.id, series, l.seasons))
  const blocked = taken.length > 0 && taken.every((t) => t.all)
  const some = playable || taken.some((t) => t.all || t.requested.size > 0 || t.complete.size > 0)
  const others = theirs.length === 0 ? null
    : blocked && openRequests(data?.items, metadataId).length === 0 ? 'Already requested on this server.'
      : series ? 'Some seasons are already requested on this server.' : 'Already requested on this server for one of your libraries.'
  // A film that plays needs no request. A series that plays needs the options to say which seasons are missing.
  const none = blocked || (playable && (!series || !options)) || options?.libraries.length === 0
  return { offer: none ? 'none' : some ? 'more' : 'new', others }
}

/** A season's name: the provider's, else "Season 2" or "Specials". */
export const seasonName = (s: { number: number; name?: string | null }) => s.name || (s.number === 0 ? 'Specials' : `Season ${s.number}`)

/** "10 episodes · 2019", of what is known. */
export const seasonFacts = (s: { episode_count?: number; air_date?: string | null }) =>
  [s.episode_count !== undefined && (s.episode_count === 1 ? '1 episode' : `${s.episode_count} episodes`), s.air_date?.slice(0, 4)].filter(Boolean).join(' · ')

/** True while any request for the title is in flight, from any component. */
export const useRequestInFlight = (metadataId: string) => useIsMutating({ mutationKey: createRequestKey(metadataId) }) > 0

/** Puts the request records in the caller's request list (so the card shows them at once), then reloads it. A record
    that is in the list already (moss gave back an open request) is replaced, not added twice. moss can also answer with
    another user's request that covers what was asked: that one is not the caller's, so it stays out. */
export function recordCreated(client: QueryClient, created: TitleRequestCreated, userId: string | undefined) {
  const { also_created: more = [], ...first } = created
  const records: TitleRequest[] = [first, ...more].filter((r) => r.user_id === userId)
  const ids = new Set(records.map((r) => r.id))
  client.setQueryData(myRequestsQuery().queryKey, (old) => {
    const items = [...records, ...(old?.items ?? []).filter((r) => !ids.has(r.id))]
    return { items, total: items.length, others: old?.others ?? [] }
  })
  void client.invalidateQueries({ queryKey: myRequestsQuery().queryKey })
  // The card shows "In your library" when moss added the title.
  void client.invalidateQueries({ queryKey: titleMetadataKeys.one(first.metadata_id) })
  // The title page shows the request in its episode rows.
  void refreshAcquisition(client)
}

/** The toast text for moss's answer. */
export function createdText({ created, existing }: CreateAnswer): string {
  if (existing) return 'Already requested.'
  if (created.state === 'pending' || !created.title_id) return STATE_TEXT[created.state]
  return created.searching ? 'Added to your library. Searching for releases.' : 'Added to your library.'
}

/** moss refused what is already requested in the library (409 `request_exists`): a film with an open request, or
    seasons that only other users' requests cover. */
export const isRequestExists = (err: unknown) => err instanceof ApiError && err.code === 'request_exists'

/** The request mutation for one title, shared by the card and the Request dialog. On success it
    updates the caches and shows a toast (with Open when the title is in the library). On `request_exists` it reloads
    the request list, so the open request shows, and says "Already requested." */
export function useCreateRequest(metadataId: string) {
  const client = useQueryClient()
  const toast = useToast()
  const navigate = useNavigate()
  const { state } = useAuth()
  const userId = state.status === 'signedIn' ? state.user.id : undefined
  return useMutation({
    mutationKey: createRequestKey(metadataId),
    mutationFn: createRequest,
    onSuccess: (answer) => {
      recordCreated(client, answer.created, userId)
      const titleId = answer.created.title_id
      toast(createdText(answer), titleId ? { action: { label: 'Open', onClick: () => void navigate(`/title/${titleId}`) } } : undefined)
    },
    onError: (err) => {
      if (!isRequestExists(err)) return
      void client.invalidateQueries({ queryKey: myRequestsQuery().queryKey })
      toast('Already requested.')
    },
  })
}

/** The moss servers kow knows. kow talks to one server: the one in `config.json` (`apiBase`), else the page's own. */
export function knownServers(): Array<{ id: string; name: string }> {
  const base = getConfig().apiBase
  let name = base
  try { name = new URL(base || window.location.origin, window.location.href).host } catch { /* keep the raw value */ }
  return [{ id: base, name: name || 'This Server' }]
}

/** A request's state for the person who made it, in the stage names of the title page. */
export const STATE_TEXT: Record<TitleRequest['state'], string> = {
  pending: 'Requested. Waiting for approval.',
  wanted: 'Requested. kownip searches until it finds a release.',
  grabbed: 'Found a release; downloading.',
  available: 'Added to the library.',
  declined: 'The request was declined.',
  cancelled: 'The request was cancelled.',
}

/** A request's state for the person who made it, with the episode count of a series ("6 of 12 episodes."). A `wanted`
    request that has some episodes reads as Not found yet, with what is still missing and the next search. */
export function requestStateText(r: TitleRequest, now = Date.now()): string {
  const count = episodesLine(r)
  if (r.state === 'wanted' && (r.episodes_covered ?? 0) > 0) {
    const reason = r.reason ? `${r.reason.charAt(0).toUpperCase()}${r.reason.slice(1).replace(/\.$/, '')}.` : ''
    const next = r.next_search_at ? `Tries again ${until(r.next_search_at, now)}.` : ''
    return ['Not found yet.', reason, next, count ? `${count}.` : ''].filter(Boolean).join(' ')
  }
  return [STATE_TEXT[r.state], count && r.state !== 'available' ? `${count}.` : ''].filter(Boolean).join(' ')
}

export const MONITORS: Array<{ value: Monitor; label: string }> = [
  { value: 'all', label: 'All Episodes' },
  { value: 'future', label: 'Future Episodes' },
  { value: 'missing', label: 'Missing Episodes' },
  { value: 'existing', label: 'Existing Episodes' },
  { value: 'first', label: 'First Season' },
  { value: 'latest', label: 'Latest Season' },
  { value: 'none', label: 'None' },
]

/** What the Request dialog holds. `profile_id` null follows the library's profile; `client_id` null is automatic. */
export type RequestDraft = {
  library_id: string | null
  profile_id: string | null
  client_id: string | null
  tags: string[]
  folder: string
  search: boolean
  seasons: number[]
  monitor: Monitor
  /** Null follows the seasons asked for: moss sets it. */
  monitor_new_seasons: 'all' | 'none' | null
  series_type: 'standard' | 'daily' | 'anime'
  minimum_availability: 'announced' | 'in_cinemas' | 'released'
}

export function draftFrom(o: RequestOptions): RequestDraft {
  const d = o.defaults
  return {
    // moss's default, never the first library by name: with none, the user picks one.
    library_id: d.library_id ?? o.libraries.find((l) => l.default)?.id ?? null,
    profile_id: null,
    client_id: null,
    tags: d.tags,
    folder: '',
    search: d.search,
    seasons: d.seasons,
    monitor: (d.monitor as Monitor | null) ?? 'all',
    monitor_new_seasons: null,
    series_type: (d.series_type as RequestDraft['series_type'] | null) ?? 'standard',
    minimum_availability: (d.minimum_availability as RequestDraft['minimum_availability'] | null) ?? 'released',
  }
}

/** The seasons a request into the library names: a library that holds the series lists its own seasons, in the
    series' episode order. */
export const librarySeasons = (o: RequestOptions, libraryId: string | null) =>
  o.libraries.find((l) => l.id === libraryId)?.seasons ?? o.seasons

/** The draft's seasons after the library changes to `libraryId`: the picks stay when both libraries list the same
    seasons; otherwise the numbers mean other episodes, so every season of the new library but the specials is picked. */
export function seasonsForLibrary(o: RequestOptions, draft: RequestDraft, libraryId: string): number[] {
  const numbers = (id: string | null) => librarySeasons(o, id).map((s) => `${s.number}:${s.episode_count}`).join()
  if (numbers(draft.library_id) === numbers(libraryId)) return draft.seasons
  return librarySeasons(o, libraryId).map((s) => s.number).filter((n) => n > 0)
}

/** The profile a request into the library takes when none is picked. */
export const libraryProfile = (o: RequestOptions, libraryId: string | null) =>
  o.libraries.find((l) => l.id === libraryId)?.profile_id ?? o.defaults.profile_id

/** The body for the draft. The library (and, for a series, the seasons) always go; an advanced field goes only when
    the caller may set it and it differs from moss's default, so a body without changes asks for the defaults. */
export function requestBody(o: RequestOptions, draft: RequestDraft): RequestBody {
  const d = o.defaults
  const body: RequestBody = { metadata_id: o.metadata_id }
  if (draft.library_id) body.library_id = draft.library_id
  const series = o.kind === 'series'
  if (series && librarySeasons(o, draft.library_id).length > 0) body.seasons = draft.seasons.toSorted((a, b) => a - b)
  if (!o.advanced) return body
  if (draft.profile_id && draft.profile_id !== libraryProfile(o, draft.library_id)) body.profile_id = draft.profile_id
  if (draft.client_id) body.client_id = draft.client_id
  if (draft.tags.join() !== d.tags.join()) body.tags = draft.tags
  if (draft.folder.trim()) body.folder = draft.folder.trim()
  if (draft.search !== d.search) body.search = draft.search
  if (series) {
    if (draft.monitor !== (d.monitor ?? 'all')) body.monitor = draft.monitor
    if (draft.monitor_new_seasons) body.monitor_new_seasons = draft.monitor_new_seasons
    if (draft.series_type !== (d.series_type ?? 'standard')) body.series_type = draft.series_type
  } else if (draft.minimum_availability !== (d.minimum_availability ?? 'released')) {
    body.minimum_availability = draft.minimum_availability
  }
  return body
}

/** The fields of the dialog's More options view, by the name the view shows. */
const MORE_FIELDS: Array<[keyof RequestBody, string]> = [
  ['client_id', 'Download Client'], ['monitor', 'Monitor'], ['monitor_new_seasons', 'Monitor New Seasons'], ['series_type', 'Series Type'],
  ['minimum_availability', 'Minimum Availability'], ['folder', 'Folder Name'], ['search', 'Search Now'],
]

/** The More options that differ from the defaults, or what the view holds when none does. */
export function moreSummary(o: RequestOptions, draft: RequestDraft): string {
  const body = requestBody(o, draft)
  const changed = MORE_FIELDS.filter(([field]) => field in body).map(([, label]) => label)
  if (changed.length > 0) return `Changed: ${changed.join(', ')}`
  return `Download client, ${o.kind === 'series' ? 'monitoring' : 'availability'}, folder name`
}

/** Why moss would refuse the folder name, or null. An empty name is not sent (the library's naming scheme names the
    folder). moss gives the final answer. */
export function folderProblem(raw: string): string | null {
  const name = raw.trim()
  if (!name) return null
  if (name === '.' || name === '..') return 'Error: the folder name cannot be "." or "..".'
  if (/[/\\]/.test(name)) return 'Error: the folder name cannot contain "/" or "\\". Give one folder, not a path.'
  // eslint-disable-next-line no-control-regex -- control characters are what it looks for
  if (/[\u0000-\u001f\u007f]/.test(name)) return 'Error: the folder name cannot contain control characters.'
  if (new TextEncoder().encode(name).length > 255) return 'Error: the folder name is too long (more than 255 bytes).'
  return null
}

const FIELD_NAMES: Record<string, string> = {
  profile_id: 'the quality profile', client_id: 'the download client', tags: 'the tags', folder: 'the folder name',
  search: 'Search Now', monitor: 'Monitor', monitor_new_seasons: 'Monitor New Seasons', series_type: 'the series type',
  minimum_availability: 'the minimum availability',
}

/** The text for a refused request. */
export function requestRefusal(err: unknown): string {
  if (isRequestExists(err)) return 'Already requested.'
  if (err instanceof ApiError && err.code === 'missing_permission') {
    const field = (err.details as { field?: unknown } | undefined)?.field
    const what = typeof field === 'string' ? FIELD_NAMES[field] ?? field : undefined
    return what ? `You do not have permission to set ${what}.` : 'You do not have permission to make this request.'
  }
  return refusalText(err, "Couldn't request the title")
}
