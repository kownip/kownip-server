// What a delete leaves in the query cache: search and the information modal must not say that a library has the title.
import { expect, test, vi } from 'vitest'
import { QueryClient } from '@tanstack/react-query'
import { titleMetadataKeys } from '@kow/shared'
import { titleFilesChanged } from '../changed'
import { searchKeys } from '../queries/search'
import { deleteTitleNow } from './dropTitle'

const MOVIE = { kind: 'movie', id: 't1', title: 'Night Train' } as const
const RECORD = titleMetadataKeys.one('m1')
const PAGE = searchKeys.page('night', '', '')
const KEYS = [RECORD, PAGE, [...searchKeys.online, 'night', '', undefined], ['my-requests']]

function cache() {
  const client = new QueryClient()
  client.setQueryData(RECORD, { id: 'm1', library_items: [{ kind: 'movie', id: 't1', library_id: 'l1' }, { kind: 'movie', id: 't2', library_id: 'l2' }] })
  client.setQueryData(PAGE, { pages: [{ items: [{ kind: 'movie', id: 't1' }, { kind: 'movie', id: 'm9' }] }], pageParams: [undefined] })
  client.setQueryData(KEYS[2]!, { items: [{ kind: 'movie', id: 't1' }] })
  client.setQueryData(KEYS[3]!, { items: [], total: 0 })
  return client
}
const old = (client: QueryClient) => KEYS.map((key) => client.getQueryState(key)?.isInvalidated)

test('a file delete marks the search answers, the provider records and the requests as old', () => {
  const client = cache()
  titleFilesChanged(client)
  expect(old(client)).toEqual([true, true, true, true])
})

test('a title delete takes the title out of them at once, and marks them as old when moss has answered', async () => {
  let answer!: (r: Response) => void
  vi.stubGlobal('fetch', vi.fn(() => new Promise<Response>((resolve) => { answer = resolve })))
  const client = cache()
  const done = deleteTitleNow(client, MOVIE, { deleteFiles: true, exclude: false }, vi.fn())
  expect(client.getQueryData(RECORD)).toEqual({ id: 'm1', library_items: [{ kind: 'movie', id: 't2', library_id: 'l2' }] })
  expect(client.getQueryData(PAGE)).toMatchObject({ pages: [{ items: [{ id: 'm9' }] }] })
  expect(vi.mocked(fetch).mock.calls[0]![1]).toMatchObject({ method: 'DELETE', keepalive: true }) // it survives leaving the app
  answer(new Response(null, { status: 204 }))
  await done
  expect(old(client)).toEqual([true, true, true, true])
  vi.unstubAllGlobals()
})
