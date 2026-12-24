import { expect, test, vi } from 'vitest'
import pkg from '../../package.json'
import { audioPickFor, browserName, clearItemAudio, clearItemSubtitle, clientIdentity, loadItemAudio, loadSubtitle, preferencesOf, requestPlayback, resumeAt, saveItemAudio, saveSubtitle } from './playback'


test('a subtitle pick can select a specific track, a language, off, or a burned-in track', () => {
  expect(preferencesOf({ subtitle: { off: true } })).toMatchObject({ preferences: { subtitle_mode: 'off' } })
  expect(preferencesOf({ subtitle: { track: 4, fileId: 'f1' } })).toEqual({ subtitle_track: 4, file_id: 'f1' })
  expect(preferencesOf({ subtitle: { language: 'ja' } })).toMatchObject({ preferences: { subtitle_mode: 'on', subtitle_languages: ['ja'] } })
  expect(preferencesOf({ subtitle: { burn: 4, fileId: 'f1' } })).toEqual({ burn_subtitle: 4, file_id: 'f1' })
})

test('a request names one file: the chosen file, else the file of a track pick; a track of another file is not sent', () => {
  expect(preferencesOf({ fileId: 'f2' })).toEqual({ file_id: 'f2' })
  expect(preferencesOf({ fileId: 'f2', subtitle: { track: 3, fileId: 'f2' }, audio: { track: 2, fileId: 'f1' } })).toEqual({ subtitle_track: 3, file_id: 'f2' })
  expect(preferencesOf({ subtitle: { track: 3, fileId: 'f2' }, audio: { track: 2, fileId: 'f2' } })).toEqual({ subtitle_track: 3, audio_track: 2, file_id: 'f2' })
  expect(preferencesOf({ fileId: 'f2', audio: { language: 'en' }, subtitle: { off: true } })).toEqual({ file_id: 'f2', preferences: { audio_languages: ['en'], subtitle_mode: 'off' } })
})

test('an audio pick asks for a track of a file by its number, or for a language', () => {
  expect(preferencesOf({ audio: { track: 2, fileId: 'f1' } })).toEqual({ audio_track: 2, file_id: 'f1' })
  expect(preferencesOf({ audio: { language: 'en' } })).toEqual({ preferences: { audio_languages: ['en'] } })
})

test('a saved audio track is used only for its own file while it has that track; else the saved language decides', () => {
  const file = { id: 'f1', tracks: [{ type: 'audio', number: 1 }, { type: 'audio', number: 2 }, { type: 'subtitle', number: 3 }] }
  const saved = { language: 'en', track: { number: 2, fileId: 'f1' } }
  expect(audioPickFor(saved, file)).toEqual({ track: 2, fileId: 'f1' })
  expect(audioPickFor(saved, { ...file, id: 'f2' })).toEqual({ language: 'en' })
  expect(audioPickFor({ language: 'en', track: { number: 3, fileId: 'f1' } }, file)).toEqual({ language: 'en' })
  expect(audioPickFor({ track: { number: 3, fileId: 'f1' } }, file)).toBeUndefined()
  expect(audioPickFor(null, file)).toBeUndefined()
})

test('episode audio and subtitle choices are saved together and can inherit defaults again', async () => {
  let value: Record<string, unknown> = { version: 1 }
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'PUT') value = JSON.parse(init.body as string).value
    return new Response(JSON.stringify({ value }), { status: 200 })
  }))
  try {
    await Promise.all([saveItemAudio('episode-1', { track: 2, fileId: 'file-1', language: 'ja' }), saveSubtitle('episode-1', { track: 3 }, 'file-1')])
    expect(value).toMatchObject({ audioTrack: 2, audioFileId: 'file-1', audioLanguage: 'ja' })
    expect(await loadItemAudio('episode-1')).toEqual({ language: 'ja', track: { number: 2, fileId: 'file-1' } })
    expect(await loadSubtitle('episode-1')).toEqual({ pick: { track: 3 }, fileId: 'file-1' })
    await clearItemAudio('episode-1')
    expect(await loadItemAudio('episode-1')).toBeNull()
    expect(await loadSubtitle('episode-1')).toEqual({ pick: { track: 3 }, fileId: 'file-1' })
    await clearItemSubtitle('episode-1')
    expect(await loadSubtitle('episode-1')).toBeNull()
  } finally { vi.unstubAllGlobals() }
})

test('a document from before track numbers loads its audio language alone', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ value: { version: 1, audioLanguage: 'en' } }), { status: 200 })))
  try {
    expect(await loadItemAudio('movie-1')).toEqual({ language: 'en' })
  } finally { vi.unstubAllGlobals() }
})

test('no saved choice (moss answers 404 no_preference) loads as null, not undefined', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { code: 'no_preference', message: 'No preference' } }), { status: 404, headers: { 'content-type': 'application/json' } })))
  try {
    expect(await loadSubtitle('episode-2')).toBeNull()
    expect(await loadItemAudio('episode-2')).toBeNull()
  } finally { vi.unstubAllGlobals() }
})

const UA = {
  chrome: 'Mozilla/5.0 (Macintosh) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36',
  edge: 'Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 Chrome/130.0 Safari/537.36 Edg/130.0',
  firefox: 'Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0',
  safari: 'Mozilla/5.0 (Macintosh) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15',
}

test('a page that shows a place goes on there; without one Play asks for no place, so moss decides', () => {
  const place = { position_ms: 240_000, duration_ms: 600_000, watched: false }
  expect(resumeAt(place)).toBe(240_000)
  for (const none of [undefined, null, { ...place, position_ms: 0 }, { ...place, watched: true }]) expect(resumeAt(none)).toBeUndefined()
})

test('the browser is named from its user agent', () => {
  expect(Object.values(UA).map((ua) => browserName(ua))).toEqual(['Chrome', 'Edge', 'Firefox', 'Safari'])
  expect(browserName('')).toBe('')
})

test('the client identity is the app name with the browser, and the app version', () => {
  expect(clientIdentity(UA.chrome)).toEqual({ client_name: 'kownip Web (Chrome)', client_version: pkg.version })
  expect(clientIdentity('')).toMatchObject({ client_name: 'kownip Web' })
  expect(clientIdentity(UA.chrome).client_name.length).toBeLessThanOrEqual(64)
})

test('a playback request sends the client name and version, and the same player id each time', async () => {
  const fetch = vi.fn(async () => new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } }))
  vi.stubGlobal('fetch', fetch)
  try {
    await requestPlayback('item-1')
    await requestPlayback('item-2', { quality: '720p' })
    const [body, next] = fetch.mock.calls.map((call) => JSON.parse((call as unknown as [string, RequestInit])[1].body as string))
    expect(body.player_id).toMatch(/^.{1,64}$/)
    expect(next.player_id).toBe(body.player_id)
    expect(body).toMatchObject({ client_name: expect.stringMatching(/^kownip Web/), client_version: pkg.version })
  } finally { vi.unstubAllGlobals() }
})
