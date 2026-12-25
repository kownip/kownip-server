import { expect, test, vi } from 'vitest'
import { myRequestsQuery, requestOptionsQuery } from '../queries/requests'
import { createQueryClient, libraryKeys } from '@kow/shared'
import { calendarKeys } from '../queries/calendar'
import { searchKeys } from '../queries/search'
import { monitoringQuery } from '../queries/titleAdmin'
import { continueKeys, episodeKeys, oneLibraryKeys, progressKeys, seriesProgressKeys, titleKeys } from '../queries/titles'
import { WATCH_PARTY_KEYS } from '../queries/watchParty'
import { hearsKind, parseFrame, QUERY_KINDS } from './frames'
import { coveredBy, StreamRefresher } from './refresh'

test('library change frames cover libraries, search, home rows, titles and progress', () => {
  expect(coveredBy(libraryKeys.all)).toEqual({ kind: 'library' })
  expect(coveredBy(searchKeys.all)).toEqual({ kind: 'library' })
  expect(coveredBy(searchKeys.quick('heat'))).toEqual({ kind: 'library' })
  expect(coveredBy(searchKeys.page('heat', 'movie', 'lib-1'))).toEqual({ kind: 'library' })
  expect(coveredBy(['search-online', 'heat', 'movie', undefined])).toEqual({ kind: 'library' })
  expect(coveredBy(oneLibraryKeys.one('lib-1'))).toEqual({ kind: 'library', id: 'lib-1' })
  expect(coveredBy(titleKeys.one('m1'))).toEqual({ kind: 'library' })
  expect(coveredBy(episodeKeys.one('e1'))).toEqual({ kind: 'library' })
  expect(coveredBy(progressKeys.item('m1'))).toEqual({ kind: 'library' })
  expect(coveredBy(seriesProgressKeys.series('s1'))).toEqual({ kind: 'library' })
  expect(coveredBy(continueKeys.all)).toEqual({ kind: 'library', also: ['progress'] })
  expect(coveredBy(['title-acquisition', 'm1'])).toEqual({ kind: 'library' })
  expect(coveredBy(requestOptionsQuery('m1').queryKey)).toEqual({ kind: 'library' })
  expect(coveredBy(monitoringQuery('s1').queryKey)).toEqual({ kind: 'library' })
})

test.each([['request', 'r1'], ['asked', 'm1'], ['library', 'lib-1']] as const)('the caller\'s requests are read again on a change of the kind %s', async (kind, id) => {
  const client = createQueryClient()
  const { queryKey } = myRequestsQuery()
  const refresher = new StreamRefresher(client, ['request', 'asked', 'library', 'calendar'])
  await client.fetchQuery({ queryKey, queryFn: async () => ({ items: [], total: 0, others: [] }) })
  const old = () => client.getQueryState(queryKey)!.isInvalidated
  refresher.change('calendar', ['s1'])
  expect(old()).toBe(false)
  refresher.change(kind, [id])
  expect(old()).toBe(true)
  refresher.stop()
})

test('the calendar is read again when its series change and when the library changes', async () => {
  const client = createQueryClient()
  const read = vi.fn(async () => ({ items: [] }))
  const refresher = new StreamRefresher(client, ['library', 'calendar'])
  await client.fetchQuery({ queryKey: [...calendarKeys.series, '2026-12-19'], queryFn: read })
  const old = () => client.getQueryState([...calendarKeys.series, '2026-12-19'])!.isInvalidated
  expect(old()).toBe(false)
  refresher.change('calendar', ['s1'])
  expect(old()).toBe(true)
  await client.fetchQuery({ queryKey: [...calendarKeys.series, '2026-12-19'], queryFn: read })
  refresher.change('library', ['lib-1'])
  expect(old()).toBe(true)
  refresher.stop()
})

test('the list of Watch Party rooms is read again when a room opens, changes or ends', async () => {
  const frame = parseFrame('{"t":"change","kind":"watch_party","ids":["r1"]}')
  if (frame?.t !== 'change') throw new Error('not a change frame')
  const client = createQueryClient()
  const viewer = new StreamRefresher(client, QUERY_KINDS.filter((kind) => hearsKind(kind, false)))
  await client.fetchQuery({ queryKey: WATCH_PARTY_KEYS.list, queryFn: async () => [] })
  viewer.change(frame.kind, frame.ids)
  expect(client.getQueryState(WATCH_PARTY_KEYS.list)!.isInvalidated).toBe(true)
  viewer.stop()
})
