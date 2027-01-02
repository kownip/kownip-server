import { expect, test } from 'vitest'
import type { TitleRequest } from '../queries/requests'
import { openRequests, requestGroups } from '../search/requests'
import { requestEntries, scopeText } from './model'

const NOW = Date.parse('2026-12-23T12:00:00Z')
let n = 0
/** A request for season 1 of Ashfall that waits for approval. */
const request = (extra: Partial<TitleRequest> = {}): TitleRequest => ({
  id: `r${++n}`, user_id: 'u1', requested_by: 'Ada', metadata_id: 's1', title: 'Ashfall', year: 2019, kind: 'episode', library_id: 'tv', title_id: null,
  profile_id: 'p1', season: 1, episodes: [], state: 'pending', reason: null, grab_id: null, approved_by: null, searched_at: null,
  created_at: '2026-12-20T10:00:00Z', updated_at: '2026-12-20T10:00:00Z', options: {} as TitleRequest['options'], searching: false, job_id: null,
  episodes_total: null, episodes_covered: null, next_search_at: null, ...extra,
})
const film = (extra: Partial<TitleRequest> = {}) => request({ metadata_id: 'm1', title: 'Night Train', year: 2020, kind: 'movie', library_id: 'films', season: null, ...extra })
const one = (r: TitleRequest) => { const { open, finished } = requestEntries([r], NOW); return (open[0] ?? finished[0])! }

test('each state has the words of the page of its title, and what else is known', () => {
  expect(one(film())).toMatchObject({ text: 'Requested. Waiting for approval.', detail: '', scope: 'Movie' })
  expect(one(film({ state: 'wanted', reason: 'no release found yet', next_search_at: '2026-12-23T17:00:00Z' })))
    .toMatchObject({ text: 'Requested. kownip searches until it finds a release.', detail: 'No release found yet · Tries again in 5 h' })
  expect(one(film({ state: 'wanted', searching: true, next_search_at: '2026-12-23T17:00:00Z' })).detail).toBe('Searching Now')
  expect(one(request({ state: 'grabbed', episodes_total: 12, episodes_covered: 4 })).text).toBe('Found a release; downloading. 4 of 12 episodes.')
  expect(one(film({ state: 'available', title_id: 't1' }))).toMatchObject({ text: 'Added to the library.', detail: '', titleId: 't1' })
  expect(one(film({ state: 'declined', reason: 'we have it on disc' }))).toMatchObject({ text: 'The request was declined.', detail: 'we have it on disc' })
  expect(one(request({ state: 'declined', episodes_total: 6, episodes_covered: 0 })).text).toBe('The request was declined.')
  expect(one(film({ state: 'cancelled', reason: 'the film was deleted from the library by Alice on 2026-12-17' })))
    .toMatchObject({ text: 'The request was cancelled.', detail: 'the film was deleted from the library by Alice on 2026-12-17' })
})

test('with some episodes here, the reason and the next search are said once', () => {
  const entry = one(request({ state: 'wanted', reason: 'No release found yet for 8 of 12 episodes (E5–E12)', episodes_total: 12, episodes_covered: 4, next_search_at: '2026-12-23T17:00:00Z' }))
  expect(entry.text).toBe('Not found yet. No release found yet for 8 of 12 episodes (E5–E12). Tries again in 5 h. 4 of 12 episodes.')
  expect(entry.detail).toBe('')
})

test('only a request that waits or is searched can be cancelled', () => {
  const cancel = (state: TitleRequest['state']) => one(film({ id: 'x', state })).cancel
  expect(cancel('pending')).toEqual(['x'])
  expect(cancel('wanted')).toEqual(['x'])
  for (const state of ['grabbed', 'available', 'declined', 'cancelled'] as const) expect(cancel(state)).toEqual([])
})

test('the scope says seasons and episodes in words', () => {
  expect(scopeText([request({ season: 2 })])).toBe('Season 2')
  expect(scopeText([request({ season: 0 })])).toBe('Specials')
  expect(scopeText([request({ season: null })])).toBe('All Seasons')
  expect(scopeText([request({ episodes: [4, 3] })])).toBe('Season 1, episodes 3 and 4')
  expect(scopeText([request({ episodes: [3] })])).toBe('Season 1, episode 3')
  expect(scopeText([request({ season: 3 }), request({ season: 1 }), request({ season: 2 })])).toBe('Seasons 1–3')
  expect(scopeText([request({ season: 1 }), request({ season: 2, episodes: [1, 2, 5] })])).toBe('Season 1 · Season 2, episodes 1, 2 and 5')
})

test('the open ones come first, then the finished ones, each with the newest change first', () => {
  const at = (day: number) => `2026-12-${day}T10:00:00Z`
  const { open, finished } = requestEntries([
    film({ metadata_id: 'a', state: 'available', updated_at: at(23) }),
    film({ metadata_id: 'b', state: 'pending', updated_at: at(10) }),
    film({ metadata_id: 'c', state: 'cancelled', updated_at: at(21) }),
    film({ metadata_id: 'd', state: 'grabbed', updated_at: at(22) }),
    film({ metadata_id: 'e', state: 'declined', updated_at: at(22) }),
    film({ metadata_id: 'f', state: 'wanted', updated_at: at(12) }),
  ], NOW)
  expect(open.map((e) => e.metadataId)).toEqual(['d', 'f', 'b'])
  expect(finished.map((e) => e.metadataId)).toEqual(['a', 'e', 'c'])
})

test('seasons that read the same are one entry, the same ones as the lines of the title\'s card', () => {
  const list = [
    request({ id: 'one', season: 1, updated_at: '2026-12-21T10:00:00Z' }), request({ id: 'two', season: 2 }),
    request({ id: 'three', season: 3, state: 'grabbed', episodes_total: 8, episodes_covered: 2 }),
    request({ id: 'other', metadata_id: 's2', title: 'Another' }),
  ]
  const { open } = requestEntries(list, NOW)
  const mine = open.filter((e) => e.metadataId === 's1')
  expect(mine.map((e) => [e.scope, e.cancel, e.changedAt])).toEqual([['Seasons 1 and 2', ['one', 'two'], '2026-12-21T10:00:00Z'], ['Season 3', [], '2026-12-20T10:00:00Z']])
  expect(mine).toHaveLength(requestGroups(openRequests(list, 's1'), NOW).length)
})

test('finished seasons are joined only when they were asked for together and ended for one reason', () => {
  const declined = (season: number, extra: Partial<TitleRequest> = {}) => request({ season, state: 'declined', reason: 'too long', ...extra })
  const scopes = (list: TitleRequest[]) => requestEntries(list, NOW).finished.map((e) => e.scope).sort()
  expect(scopes([declined(1), declined(2)])).toEqual(['Seasons 1 and 2'])
  expect(scopes([declined(1), declined(2, { reason: 'not now' })])).toEqual(['Season 1', 'Season 2'])
  expect(scopes([declined(1), declined(1, { created_at: '2026-11-01T10:00:00Z' })])).toEqual(['Season 1', 'Season 1'])
})

test('a declined or cancelled one can be asked for again, unless a later request took its place', () => {
  const declined = request({ state: 'declined' })
  const again = (...others: TitleRequest[]) => requestEntries([declined, ...others], NOW).finished.find((e) => e.key === declined.id)!.again
  expect(again()).toBe(true)
  expect(again(request({ season: 2 }))).toBe(true)
  expect(again(request({ state: 'cancelled' }))).toBe(true)
  expect(again(request())).toBe(false)
  expect(again(request({ season: null }))).toBe(false)
  expect(again(request({ state: 'available', season: 1 }))).toBe(false)
  expect(one(film({ state: 'available' })).again).toBe(false)
  expect(one(film({ state: 'cancelled', title: null })).again).toBe(false)
})
