import { api, type components } from '@kow/shared'

/* An administrator's searches for a title, and the grab of a release they find. */

type S = components['schemas']
export type EpisodeSearchResult = S['EpisodeSearchResult']
export type FoundRelease = S['FoundRelease']
export type ReleaseSearchResult = S['ReleaseSearchResult']
export type GrabInput = S['GrabInput']
export type GrabTarget = S['GrabTarget']

/** Shown on an indexer whose saved key moss cannot open, and on a client whose saved password or key it cannot open. */
export const SECRET_UNREADABLE_TEXT = "The saved key can't be read. Enter it again."
export const CLIENT_SECRET_UNREADABLE_TEXT = "The saved password or key can't be read. Enter it again."

/** In a search the indexer worked before: moss saved that its address was public and it now points to the local network. */
const ADDRESS_REFUSED_SEARCH_TEXT = "This indexer's address now points to your own network, so kownip stopped using it. Open the indexer and test it to allow it again."
/** In a test, moss has just decided on the address, so testing again does not change the answer. */
const ADDRESS_REFUSED_TEST_TEXT = 'kownip refused this address because it is on your own network or a reserved range.'

/** An indexer failure in plain words: what is wrong and what to do. moss's own message is technical; where it says more
    than the code (the HTTP status, what could not be read), it is added in brackets. */
export function indexerErrorText(e: { code: string; message: string }, where: 'search' | 'test' = 'search'): string {
  const detail = e.message.replace(/^indexer: /, '')
  switch (e.code) {
    case 'connect': return 'kownip could not reach the indexer. Check its URL and that it is online.'
    case 'address_refused': return where === 'test' ? ADDRESS_REFUSED_TEST_TEXT : ADDRESS_REFUSED_SEARCH_TEXT
    case 'auth': return 'The indexer refused the API key. Check the key and your account there.'
    case 'http': return `The indexer answered with an error (${detail}). Try again later, or check its URL.`
    case 'limited': return 'The request limit of the indexer is used up. Try again later.'
    case 'bad_answer': return `kownip could not read the answer of the indexer (${detail}). Check its URL and kind.`
    case 'too_large': return 'The answer of the indexer is too large to read.'
    case 'unsupported': return `kownip cannot send this request to the indexer (${detail}). Check its URL.`
    default: return e.message
  }
}

/** Why a search did not ask an indexer. An unreadable key gets the same words as the indexer's own card. */
export const skippedText = (s: { reason: string; message: string }) => (s.reason === 'secret_unreadable' ? SECRET_UNREADABLE_TEXT : s.message)

/** Searches ask every indexer and can take a while, so they wait longer than the usual request. */
export const SEARCH_TIMEOUT_MS = 180_000

/** Starts the job that searches for a movie, or for the monitored episodes of a series. */
export const searchTitle = (kind: 'movie' | 'series', id: string) =>
  api.post(kind === 'series' ? '/api/v1/admin/series/{id}/search' : '/api/v1/admin/movies/{id}/search', { path: { id } })
/** Searches for an episode, grabs the best release, and answers when that is done. */
export const searchEpisode = (id: string) => api.post('/api/v1/admin/episodes/{id}/search', { path: { id }, timeoutMs: SEARCH_TIMEOUT_MS })

/** `refresh` asks every indexer again instead of answering from moss's cache (60 minutes). Without it there is no body. */
const refreshBody = (refresh: boolean) => (refresh ? { refresh: true } : undefined)
/** Manual Search for an episode. */
export const searchEpisodeReleases = (id: string, refresh = false) =>
  api.post('/api/v1/admin/episodes/{id}/release-search', { path: { id }, body: refreshBody(refresh), timeoutMs: SEARCH_TIMEOUT_MS })
export const searchMovieReleases = (id: string, refresh = false) =>
  api.post('/api/v1/admin/movies/{id}/release-search', { path: { id }, body: refreshBody(refresh), timeoutMs: SEARCH_TIMEOUT_MS })

export const createGrab = (body: GrabInput) => api.post('/api/v1/admin/grabs', { body })
