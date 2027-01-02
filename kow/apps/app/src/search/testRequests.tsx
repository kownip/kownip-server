// moss's answers about titles and requests, for the tests of a title's page, of the search and of the Request dialog.
import { render } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, type InitialEntry } from 'react-router'
import { AuthProvider, ToastProvider, type SearchHit } from '@kow/shared'
import { vi } from 'vitest'
import type { RequestList, RequestOptions, TitleRequest } from '../queries/requests'
import { acquisitionClient } from '../testAcquisition'
import { useCreateRequest } from './requests'

export const FILM_HIT: SearchHit = { kind: 'movie', id: 'm1', title: 'Night Train', subtitle: '2020', tier: 'exact', matched: 'title', discovery: true, year: 2020 }
export const SERIES_HIT: SearchHit = { kind: 'series', id: 's1', title: 'Ashfall', subtitle: '2019', tier: 'exact', matched: 'title', discovery: true, year: 2019 }

export const meta = (id: string, kind: 'movie' | 'series', libraryItems: unknown[] = []) => ({
  id, kind, provider: 'tmdb', provider_id: '1', title: kind === 'movie' ? 'Night Train' : 'Ashfall', year: kind === 'movie' ? 2020 : 2019,
  runtime_s: kind === 'movie' ? 8100 : undefined, content_rating: 'PG-13', overview: 'A train at night.', genres: ['Drama', 'Mystery'], keywords: [], production_companies: [],
  networks: [], detailed: true, fetched_at: '2026-11-01T00:00:00Z', aliases: [], library_items: libraryItems,
})

export const person = (name: string, extra: object) => ({
  provider: 'tmdb', provider_id: name, credit_id: name, name, original_name: name, gender: 0, known_for_department: '', popularity: 0,
  profile_url: '', character: '', department: '', job: '', order: 0, episode_count: 0, ...extra,
})
/** What the provider says about the title, with the stored row in it. */
export const details = (row: object, extra: object = {}) => ({
  ...row, backdrop_url: 'https://img.example/back.jpg', external_ids: { tmdb: '77', imdb: 'tt77' },
  cast: [person('Ana Lead', { character: 'The Guard' })], crew: [person('Dee Rector', { department: 'Directing', job: 'Director' })], ...extra,
})

export const DEFAULTS = { library_id: 'tv', profile_id: 'p1', client_id: null, tags: [], folder: null, search: true }
export const GUIDE_SEASONS = [
  { number: 0, name: 'Specials', episode_count: 2, available_count: 0, air_date: null },
  { number: 1, name: 'Season 1', episode_count: 10, available_count: 0, air_date: '2019-04-01' },
  { number: 2, name: 'Season 2', episode_count: 8, available_count: 0, air_date: '2021-04-01' },
]
export const SERIES_OPTIONS = (advanced: boolean, animeSeasons = GUIDE_SEASONS): RequestOptions => ({
  metadata_id: 's1', kind: 'series', advanced, needs_approval: false,
  libraries: [
    { id: 'tv', name: 'TV', profile_id: 'p1', default: true, seasons: GUIDE_SEASONS },
    { id: 'anime', name: 'Anime', profile_id: 'p2', default: false, seasons: animeSeasons },
  ],
  profiles: advanced ? [{ id: 'p1', name: 'HD-1080p', default: true }, { id: 'p2', name: 'Ultra-HD', default: false }] : [],
  clients: advanced ? [{ id: 'c1', name: 'SABnzbd', protocol: 'usenet', default: true }] : [],
  tags: advanced ? ['anime', 'kids'] : [],
  seasons: GUIDE_SEASONS,
  defaults: { ...DEFAULTS, monitor: 'all', monitor_new_seasons: null, series_type: 'standard', minimum_availability: null, seasons: [1, 2] },
})
export const FILM_OPTIONS = (advanced: boolean): RequestOptions => ({
  metadata_id: 'm1', kind: 'movie', advanced, needs_approval: false,
  libraries: [{ id: 'films', name: 'Films', profile_id: 'p1', default: true, seasons: [] }],
  profiles: advanced ? [{ id: 'p1', name: 'HD-1080p', default: true }, { id: 'p2', name: 'Ultra-HD', default: false }] : [],
  clients: advanced ? [{ id: 'c1', name: 'SABnzbd', protocol: 'usenet', default: true }] : [],
  tags: [],
  seasons: [],
  defaults: { ...DEFAULTS, library_id: 'films', monitor: null, monitor_new_seasons: null, series_type: null, minimum_availability: 'released', seasons: [] },
})

export const created = (state: string) => ({
  id: 'r1', user_id: 'u1', requested_by: 'Ada', metadata_id: 'm1', title: 'Night Train', year: 2020, kind: 'movie', library_id: 'films',
  profile_id: 'p1', season: null, episodes: [], state, reason: null, grab_id: null, approved_by: null, searched_at: null,
  created_at: '2026-11-26T10:00:00Z', updated_at: '2026-11-26T10:00:00Z', options: {}, title_id: null, searching: false,
  next_search_at: null, job_id: null, episodes_total: null, episodes_covered: null,
})

export type Call = { method: string; path: string; query: string; body?: unknown }
export type Answer = [number, unknown?]
/** A fixed answer, or a function that gives one (for an answer that changes or waits). */
export type Reply = Answer | (() => Answer | Promise<Answer>)
export function server(answers: Record<string, Reply> = {}) {
  const calls: Call[] = []
  const fixed: Record<string, Reply> = {
    'GET /api/v1/auth/me': [200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin: true }],
    'GET /api/v1/metadata/m1': [200, meta('m1', 'movie')],
    'GET /api/v1/metadata/s1': [200, meta('s1', 'series')],
    'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'))],
    'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'))],
    'GET /api/v1/requests': [200, { items: [], others: [] }],
    'POST /api/v1/requests': [201, created('pending')],
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const [path = '', query = ''] = String(url).split('?')
    const method = init?.method ?? 'GET'
    calls.push({ method, path, query, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    const reply = answers[`${method} ${path}`] ?? fixed[`${method} ${path}`] ?? [404, { error: { code: 'not_found', message: 'no' } }]
    const answer = typeof reply === 'function' ? await reply() : reply
    return new Response(JSON.stringify(answer[1] ?? {}), { status: answer[0] })
  }))
  return {
    posts: () => calls.filter((c) => c.method === 'POST').map((c) => c.body),
    gets: (path: string) => calls.filter((c) => c.method === 'GET' && c.path === path).length,
  }
}
export const refuse = (status: number, code: string, message: string, details?: unknown): Answer => [status, { error: { code, message, details } }]

export function mount(node: React.ReactNode, at: InitialEntry = '/') {
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AuthProvider><MemoryRouter initialEntries={[at]}><ToastProvider>{node}</ToastProvider></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  return client
}

/** A POST answer that waits until `release` is called. */
export function held(answer: Answer) {
  let release = () => {}
  const wait = new Promise<void>((resolve) => { release = resolve })
  return { reply: async (): Promise<Answer> => { await wait; return answer }, release: () => release() }
}

export const NOT_ADMIN: Answer = [200, { id: 'u2', username: 'kit', display_name: 'Kit', is_admin: false }]
export const noLibraries = (o: RequestOptions): Answer => [200, { ...o, libraries: [], seasons: [], defaults: { ...o.defaults, library_id: null } }]

export const asked = (others: RequestList['others']): Answer => [200, { items: [], total: 0, others }]
export const FILM_ASKED: RequestList['others'][number] = { metadata_id: 'm1', library_id: 'films', season: null }
export const season = (n: number): RequestList['others'][number] => ({ metadata_id: 's1', library_id: 'tv', season: n })

export const row = (playable: boolean) => [{ kind: 'series', id: 'lib1', library_id: 'tv', playable }]
export const seriesMeta = (playable: boolean): Answer => [200, meta('s1', 'series', row(playable))]
export const mine = (...items: Array<Partial<TitleRequest>>) => ({ items: items.map((r, i) => ({ ...created('pending'), id: `r${i}`, metadata_id: 's1', kind: 'episode', library_id: 'tv', ...r })), total: items.length, others: [] })
export const options = (have: Record<number, number> = {}): Answer => {
  const seasons = GUIDE_SEASONS.map((s) => ({ ...s, available_count: have[s.number] ?? 0 }))
  const o = SERIES_OPTIONS(false, seasons)
  return [200, { ...o, seasons, libraries: [{ ...o.libraries[0]!, seasons }] }]
}

/** A request button of another component for the same title. */
export function OtherRequest() {
  const quick = useCreateRequest('m1')
  return <button type="button" onClick={() => quick.mutate({ metadata_id: 'm1' })}>Elsewhere</button>
}
