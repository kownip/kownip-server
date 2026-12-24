// The kind of an id comes from one request, so no page view asks moss for something that is not there.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { loadFiles, loadItem, loadTitle } from './titleCalls'

const answers: Record<string, object> = {
  m1: { kind: 'movie', movie: { id: 'm1', files: [] } },
  s1: { kind: 'series', series: { id: 's1' } },
  e1: { kind: 'episode', episode: { id: 'e1', series_id: 's1', files: [] } },
}
let asked: string[] = []
beforeEach(() => {
  asked = []
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const path = new URL(url, 'http://moss').pathname
    asked.push(path)
    const answer = path.startsWith('/api/v1/items/') ? answers[path.slice('/api/v1/items/'.length)] : undefined
    return new Response(JSON.stringify(answer ?? { error: { code: 'not_found', message: 'no' } }), { status: answer ? 200 : 404 })
  }))
})
afterEach(() => vi.unstubAllGlobals())

test('a film, a series and an episode each take one request', async () => {
  expect(await loadTitle('m1')).toEqual(answers.m1)
  expect(await loadTitle('s1')).toEqual(answers.s1)
  expect(await loadItem('e1')).toEqual(answers.e1)
  expect(await loadFiles('e1')).toEqual({ kind: 'episode', files: [], seriesId: 's1' })
  expect(asked).toEqual(['m1', 's1', 'e1', 'e1'].map((id) => `/api/v1/items/${id}`))
})

test('an episode is no title, a series is no item to play, and an unknown id is not found', async () => {
  for (const load of [() => loadTitle('e1'), () => loadItem('s1'), () => loadTitle('x')]) await expect(load()).rejects.toMatchObject({ status: 404 })
})
