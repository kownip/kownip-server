import { expect, test } from 'vitest'
import { ApiError } from '@kow/shared'
import type { RuleFileFormat, RuleFileProfile, RuleFileQuality, RuleFileReading } from '../api/queries/ruleFiles'
import { fileName, formatChoices, importBody, isPlain, qualityChanges, refusalText, saveLabel, singleFormat, startChoices, storedText, undecided } from './ruleFileModel'

const format = (ref: string, over: Partial<RuleFileFormat> = {}): RuleFileFormat => ({
  ref, name: ref.toUpperCase(), state: 'new', existing_id: null, guide_id: null, free_name: null, needs_choice: false, source: [], notes: [],
  format: { name: ref.toUpperCase(), conditions: [{ type: 'title', pattern: ref }] }, ...over,
})
const clash = (ref: string) => format(ref, { state: 'clash', existing_id: `id-${ref}`, free_name: `${ref.toUpperCase()} (2)` })
const same = (ref: string) => format(ref, { state: 'same', existing_id: `id-${ref}` })
const leftOut = (ref: string) => format(ref, { state: 'left_out', format: null })
const profile = (name: string, scored: string[]): RuleFileProfile => ({
  name, guide_id: null, notes: [],
  profile: { name, items: [{ qualities: ['sdtv'], allowed: true }], cutoff: 0, upgrade_allowed: true, scores: scored.map((ref) => ({ format: ref, score: 5 })) },
})
const reading = (over: Partial<RuleFileReading>): RuleFileReading => ({ kind: 'custom-formats', app: null, needs_app: false, formats: [], profiles: [], qualities: [], notes: [], ...over })

test('a new format is added, one that is here is not, and a clash keeps the one here until a person says otherwise', () => {
  const r = reading({ formats: [format('a'), same('b'), clash('c'), leftOut('d')] })
  const choices = startChoices(r)
  expect(choices.formats).toEqual({ a: 'add', b: 'here', c: 'here', d: 'skip' })
  expect(importBody(r, choices).formats.map((f) => f.format.name)).toEqual(['A'])
  choices.formats.c = 'add'
  expect(importBody(r, choices).formats.map((f) => f.format.name)).toEqual(['A', 'C (2)'])
  choices.formats.a = 'skip'
  expect(importBody(r, choices).formats.map((f) => f.ref)).toEqual(['c'])
  expect(r.formats.map((f) => formatChoices('custom-formats', f).map((o) => o.value))).toEqual([['add', 'skip'], [], ['here', 'add'], []])
  // A profile brings its new formats; there is nothing to choose.
  expect(formatChoices('quality-profiles', format('a'))).toEqual([])
})

test('a format that means something else waits for a choice', () => {
  const r = reading({ formats: [format('a', { needs_choice: true }), format('b')] })
  const choices = startChoices(r)
  expect(undecided(r, choices).map((f) => f.ref)).toEqual(['a'])
  expect(importBody(r, choices).formats.map((f) => f.ref)).toEqual(['b'])
  expect(undecided(r, { ...choices, formats: { ...choices.formats, a: 'skip' } })).toEqual([])
})

test('the scores of a profile follow the choice for their format', () => {
  const r = reading({ kind: 'quality-profiles', formats: [format('a'), same('b'), clash('c'), format('e')], profiles: [profile('P', ['a', 'b', 'c', 'stored']), profile('Q', ['e'])] })
  const choices = startChoices(r)
  choices.profiles[1]!.add = false
  choices.profiles[0]!.name = ' Mine '
  let body = importBody(r, choices)
  expect(body.profiles.map((p) => p.name)).toEqual(['Mine'])
  expect(body.profiles[0]!.scores!.map((s) => s.format)).toEqual(['a', 'id-b', 'id-c', 'stored'])
  // `e` is scored only by the profile that is left out.
  expect(body.formats.map((f) => f.ref)).toEqual(['a'])
  choices.formats.c = 'add'
  body = importBody(r, choices)
  expect(body.profiles[0]!.scores!.map((s) => s.format)).toEqual(['a', 'id-b', 'c', 'stored'])
  expect(body.formats.map((f) => f.format.name)).toEqual(['A', 'C (2)'])
  choices.formats.a = 'skip'
  expect(importBody(r, choices).profiles[0]!.scores!.map((s) => s.format)).toEqual(['id-b', 'c', 'stored'])
})

test('one format goes to the editor, at once when there is nothing to say about it', () => {
  expect(singleFormat(reading({ formats: [format('a')] }))?.ref).toBe('a')
  expect(singleFormat(reading({ formats: [format('a'), format('b')] }))).toBeUndefined()
  expect(singleFormat(reading({ formats: [same('a')] }))).toBeUndefined()
  expect(singleFormat(reading({ formats: [leftOut('a')] }))).toBeUndefined()
  expect(singleFormat(reading({ kind: 'quality-profiles', formats: [format('a')] }))).toBeUndefined()
  expect(isPlain(format('a'))).toBe(true)
  expect(isPlain(clash('a'))).toBe(false)
  expect(isPlain(format('a', { notes: [{ code: 'pattern', text: 'x', condition: 'c' }] }))).toBe(false)
})

test('a quality sends only what the file has, and shows each old and new value', () => {
  const limits = { min: 2, preferred: 10, max: null }
  const q = (over: Partial<RuleFileQuality>): RuleFileQuality => ({ quality: 'dvd', name: 'DVD', limits, title: 'DVD', current_limits: limits, current_title: 'DVD', changed: true, ...over })
  expect(qualityChanges(q({ limits: { min: 0, preferred: null, max: 40 }, title: 'Disc' }))).toEqual([
    { label: 'Title', from: 'DVD', to: 'Disc' },
    { label: 'Minimum', from: '2', to: '0' },
    { label: 'Preferred', from: '10', to: 'Unlimited' },
    { label: 'Maximum', from: 'Unlimited', to: '40' },
  ])
  const r = reading({ kind: 'quality-definitions', qualities: [q({ limits: null, title: 'Disc' }), q({ quality: 'sdtv', title: null }), q({ quality: 'cam', changed: false })] })
  expect(importBody(r, startChoices(r)).qualities).toEqual([{ quality: 'dvd', title: 'Disc' }, { quality: 'sdtv', limits }])
})

test('the button, the toast, the refusals and the file name are plain words', () => {
  const r = reading({ formats: [format('a'), format('b')] })
  expect(saveLabel(importBody(r, startChoices(r)))).toBe('Add 2 Custom Formats')
  expect(storedText({ formats: 2, profiles: 1, qualities: 0 })).toBe('Added 1 quality profile and 2 custom formats.')
  expect(storedText({ formats: 0, profiles: 0, qualities: 3 })).toBe('Changed 3 qualities.')
  expect(refusalText(new ApiError(409, 'profile_name_taken', 'x', { field: 'name', name: 'HD' }))).toBe('Another profile has the name HD. Choose another name.')
  expect(refusalText(new ApiError(400, 'invalid_rule_file', 'This file holds custom formats. Import it on the Formats page.', { reason: 'wrong_kind' }))).toBe('This file holds custom formats. Import it on the Formats page.')
  expect(refusalText(new ApiError(413, 'body_too_large', 'x'))).toMatch(/too large/)
  expect(fileName('UHD / Remux: best')).toBe('UHD_Remux_best.json')
  expect(fileName('../..')).toBe('kownip.json')
})

test('a format of a guide is added beside one with its name, and keeps its origin', () => {
  const r = reading({ kind: 'quality-profiles', profiles: [{ ...profile('HD', ['a', 'b']), guide_id: 'p1' }], formats: [{ ...clash('a'), guide_id: 'g1' }, format('b')] })
  const choices = startChoices(r)
  expect(choices.formats).toEqual({ a: 'add', b: 'add' })
  expect(formatChoices('quality-profiles', r.formats[0]!).map((o) => o.value)).toEqual(['add', 'here'])
  const body = importBody(r, choices)
  expect(body.formats.map((f) => [f.format.name, f.guide_id])).toEqual([['A (2)', 'g1'], ['B', undefined]])
  expect(body.profiles[0]!.guide_id).toBe('p1')
})
