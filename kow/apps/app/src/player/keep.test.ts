import { expect, test } from 'vitest'
import { pickFor, readKeep, wishOf, writeKeep, type Keep } from './keep'

type File = Parameters<typeof pickFor>[1]
const sub = (number: number, language: string | undefined, more: object = {}) => ({ type: 'subtitle', number, codec: 'subrip', language, default: false, forced: false, ...more })
const file = (tracks: object[], more: object = {}) => ({ id: 'f2', playable: true, container: 'matroska', tracks, ...more }) as unknown as File
const track = (n: number) => ({ track: n, fileId: 'f2' })

test('a pick becomes what the track is, not its number', () => {
  const f = file([sub(1, 'en'), sub(2, 'de', { forced: true }), sub(3, 'de', { title: 'German SDH' }), sub(4, 'es', { codec: 'dvd_subtitle' })])
  expect(wishOf({ off: true }, f)).toEqual({ off: true })
  expect(wishOf(track(2), f)).toMatchObject({ language: 'de', forced: true, hearing: false })
  expect(wishOf(track(3), f)).toMatchObject({ language: 'de', forced: false, hearing: true })
  expect(wishOf({ burn: 4, fileId: 'f2' }, f)).toMatchObject({ language: 'es', burn: true })
  expect(wishOf({ track: 3, fileId: 'other' }, f)).toBeUndefined()
})

test('the language decides, also when the files write it differently, and the region when there is a choice', () => {
  expect(pickFor({ language: 'de' }, file([sub(1, 'en'), sub(2, 'ger')]))).toEqual(track(2))
  expect(pickFor({ language: 'pt-BR' }, file([sub(1, 'pt'), sub(2, 'pt-BR')]))).toEqual(track(2))
  expect(pickFor({ language: 'pt-BR' }, file([sub(1, 'pt')]))).toEqual(track(1))
  expect(pickFor({ language: 'de' }, file([sub(1, 'en'), sub(2, undefined)]))).toBeUndefined()
})

test('a forced track and a full one never stand in for each other', () => {
  const both = file([sub(1, 'en', { forced: true }), sub(2, 'en')])
  expect(pickFor({ language: 'en' }, both)).toEqual(track(2))
  expect(pickFor({ language: 'en', forced: true }, both)).toEqual(track(1))
  expect(pickFor({ language: 'en' }, file([sub(1, 'en', { forced: true })]))).toBeUndefined()
  expect(pickFor({ language: 'en', forced: true }, file([sub(1, 'en')]))).toBeUndefined()
})

test('the kind for people who cannot hear, the title and the format choose between tracks of the language', () => {
  const f = file([sub(1, 'en', { codec: 'hdmv_pgs_subtitle' }), sub(2, 'en', { title: 'SDH' }), sub(3, 'en', { title: 'Signs' }), sub(4, 'en', { title: 'Full' })])
  expect(pickFor({ language: 'en', hearing: true, title: 'English (CC)' }, f)).toEqual(track(2))
  expect(pickFor({ language: 'en', title: 'Full' }, f)).toEqual(track(4))
  expect(pickFor({ language: 'en', picture: true }, f)).toEqual(track(1))
  expect(pickFor({ language: 'en', hearing: true }, file([sub(1, 'en')]))).toEqual(track(1)) // the language is there
})

test('the track saved for the episode wins when it fits, and not when it is in another language', () => {
  const f = file([sub(1, 'en'), sub(2, 'en'), sub(3, 'de')])
  expect(pickFor({ language: 'en' }, f, track(2))).toEqual(track(2))
  expect(pickFor({ language: 'en' }, f, track(3))).toEqual(track(1))
})

test('a track that must be burned in is picked only after a burned-in pick, and a text track goes before it', () => {
  const picture = sub(1, 'en', { codec: 'dvd_subtitle' })
  expect(pickFor({ language: 'en' }, file([picture]))).toBeUndefined()
  expect(pickFor({ language: 'en', burn: true, picture: true }, file([picture]))).toEqual({ burn: 1, fileId: 'f2' })
  expect(pickFor({ language: 'en', burn: true, picture: true }, file([picture, sub(2, 'en')]))).toEqual(track(2))
})

test('an address keeps the choices, and reads only what has the right form', () => {
  const q = new URLSearchParams()
  const keep: Keep = { series: 's1', speed: 1.5, subtitle: { language: 'de', forced: false, hearing: true, picture: false, burn: false, title: 'A & B' } }
  writeKeep(q, keep)
  expect(readKeep(new URLSearchParams(q.toString()))).toEqual(keep)
  writeKeep(q, { series: 's1' })
  expect(q.toString()).toBe('')
  expect(readKeep(q)).toBeUndefined()
  for (const bad of ['{', '3', 'null']) expect(readKeep(new URLSearchParams({ keep: bad }))).toBeUndefined()
  expect(readKeep(new URLSearchParams({ keep: '{"series":1,"speed":900,"subtitle":{"language":2}}' }))).toEqual({})
})
