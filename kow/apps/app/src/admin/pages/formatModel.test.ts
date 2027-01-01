import { expect, test } from 'vitest'
import { ApiError, NetworkError } from '@kow/shared'
import type { CustomFormat } from '../api/queries/formats'
import {
  choicesOf, cloneCondition, conditionValue, describe, removeCondition, setType, updateCondition, fromFormat, newCondition, problemWith, refusalFor, ruleText, summary, toInput, 
  type Draft, type DraftCondition,
} from './formatModel'

const cond = (type: DraftCondition['type'], over: Partial<DraftCondition> = {}): DraftCondition => ({ ...newCondition(type), ...over })
const draft = (conditions: DraftCondition[], name = 'F'): Draft => ({ name, conditions })

test('a format on the wire reads into the editor and writes back the same', () => {
  const wire: CustomFormat = {
    id: 'f1', name: 'Mixed', include_in_name: true, origin: null, created_at: '', updated_at: '',
    conditions: [
      { type: 'title', pattern: 'remux', required: true, negate: false },
      { type: 'group', pattern: '^grp$', negate: true, required: false },
      { type: 'edition', pattern: 'cut', negate: false, required: false },
      { type: 'language', value: 'French', negate: false, required: false },
      { type: 'source', value: 'bluray', negate: false, required: false },
      { type: 'resolution', value: 1080, negate: false, required: false },
      { type: 'modifier', value: 'remux', negate: false, required: false },
      { type: 'size', min_gb: 2, max_gb: 40.5, negate: false, required: false },
      { type: 'size', min_gb: 1, negate: false, required: false },
      { type: 'year', max: 1999, negate: true, required: false },
      { type: 'indexer_flag', value: 'freeleech', negate: false, required: false },
      { type: 'release_type', value: 'season_pack', negate: false, required: false },
    ],
  }
  const d = fromFormat(wire)
  expect(d.name).toBe('Mixed')
  expect(d.conditions[7]).toMatchObject({ min: '2', max: '40.5' })
  expect(d.conditions[8]).toMatchObject({ min: '1', max: '' })
  expect(problemWith(d)).toBeUndefined()
  expect(toInput(d)).toEqual({ name: 'Mixed', include_in_name: true, conditions: wire.conditions })
})

test('problemWith names the first mistake, its field and the condition', () => {
  expect(problemWith(draft([cond('title', { value: 'x' })]))).toBeUndefined()
  expect(problemWith(draft([cond('title', { value: 'x' })], ' '))).toMatchObject({ field: 'name' })
  expect(problemWith(draft([]))).toMatchObject({ field: 'conditions', text: 'Add at least one condition.' })
  expect(problemWith(draft([cond('source'), cond('title')]))).toMatchObject({ field: 'conditions', index: 1, text: 'Give a pattern.' })
  expect(problemWith(draft([cond('language', { value: ' ' })]))).toMatchObject({ index: 0, text: 'Give a language.' })
  expect(problemWith(draft([cond('resolution', { value: '10.5' })]))).toMatchObject({ text: 'Use a whole number above 0.' })
  expect(problemWith(draft([cond('resolution', { value: '0' })]))).toMatchObject({ text: 'Use a whole number above 0.' })
  expect(problemWith(draft([cond('resolution', { value: '1080' })]))).toBeUndefined()
  expect(problemWith(draft([cond('size')]))).toMatchObject({ text: 'Give a first or a last value.' })
  expect(problemWith(draft([cond('size', { min: '-1' })]))).toMatchObject({ text: 'Use a number of 0 or more.' })
  expect(problemWith(draft([cond('year', { min: '2020', max: '2000' })]))).toMatchObject({ text: 'The first value is above the last.' })
  expect(problemWith(draft([cond('year', { max: '2000' })]))).toBeUndefined()
})

test('moss refusals map to the field and condition they name', () => {
  const refuse = (code: string, details?: unknown, message = 'Condition 3 has a pattern that is not valid: x') =>
    refusalFor(new ApiError(400, code, message, details))
  expect(refuse('format_name_taken')).toEqual({ field: 'name', text: 'Another format has that name.' })
  expect(refuse('invalid_format', { reason: 'empty_name', condition: null }).field).toBe('name')
  expect(refuse('invalid_format', { reason: 'bad_pattern', condition: 2 })).toEqual({ field: 'conditions', index: 2, text: 'has a pattern that is not valid: x' })
  expect(refuse('invalid_format', { reason: 'no_conditions', condition: null }).index).toBeUndefined()
  expect(refuse('something_else').field).toBeUndefined()
  expect(refusalFor(new NetworkError('Failed to fetch')).text).toMatch(/Can't reach the server/)
})

test('a condition reads as a short phrase', () => {
  expect(describe(cond('title', { value: 'dts' }))).toBe('Release Title matches dts')
  expect(describe(cond('title', { value: 'dts', negate: true, required: true }))).toBe("Release Title doesn't match dts (required)")
  expect(describe(cond('source', { value: 'bluray' }))).toBe('Source is Blu-ray')
  expect(describe(cond('modifier', { value: 'remux', negate: true }))).toBe('Modifier is not Remux')
  expect(describe(cond('resolution', { value: '2160' }))).toBe('Resolution is 2160')
  expect(describe(cond('size', { min: '2', max: '40' }))).toBe('Size is 2 to 40 GB')
  expect(describe(cond('size', { min: '2' }))).toBe('Size is 2 GB or more')
  expect(describe(cond('year', { max: '1999' }))).toBe('Year is 1999 or less')
  expect(describe(cond('release_type', { value: 'season_pack' }))).toBe('Release Type is Season Pack')
  expect(summary(draft([cond('title', { value: 'a' }), cond('language', { value: 'French' })]))).toBe('Release Title matches a; Language is French.')
  expect(summary(draft([]))).toBe('No conditions.')
})

test('the rule text follows the shape of the conditions', () => {
  expect(ruleText(draft([cond('title')]))).toMatch(/this condition holds/)
  expect(ruleText(draft([cond('title'), cond('source')]))).toBe('A release matches when every condition holds.')
  expect(ruleText(draft([cond('title'), cond('title')]))).toMatch(/any one condition holds/)
  expect(ruleText(draft([cond('title'), cond('title'), cond('source')]))).toMatch(/alternatives/)
})

test('conditions are changed, retyped and removed', () => {
  const d = draft([cond('source', { value: 'bluray' })])
  const added = { ...d, conditions: [...d.conditions, newCondition('source')] }
  expect(added.conditions[1]!.value).toBe('web-dl')

  const edited = updateCondition(added, 1, { value: 'hdtv', negate: true })
  expect(edited.conditions[1]).toMatchObject({ value: 'hdtv', negate: true })
  expect(edited.conditions[0]).toBe(added.conditions[0])

  const typed = setType(updateCondition(d, 0, { required: true, negate: true }), 0, 'resolution')
  expect(typed.conditions[0]).toMatchObject({ type: 'resolution', value: '', required: true, negate: true, key: d.conditions[0]!.key })
  expect(setType(d, 0, 'source')).toBe(d)
  expect(removeCondition(added, 0).conditions).toEqual([added.conditions[1]])
})

test('a condition is named by what it looks for', () => {
  expect(conditionValue(cond('title', { value: ' HDR10 ' }))).toBe('HDR10')
  expect(conditionValue(cond('source'))).toBe('WEB-DL')
  expect(conditionValue(cond('size', { min: '1', max: '5' }))).toBe('1 to 5 GB')
  expect(conditionValue(cond('size', { min: '2' }))).toBe('2 GB or more')
  expect(conditionValue(cond('year', { max: '1999' }))).toBe('1999 or less')
})

test('a condition name has a length limit, and moss naming it too long maps to the condition', () => {
  const long = cond('title', { value: 'a', name: 'n'.repeat(101) })
  expect(problemWith(draft([cond('title', { value: 'a' }), long]))).toMatchObject({ field: 'conditions', index: 1 })
  expect(problemWith(draft([cond('title', { value: 'a', name: 'n'.repeat(100) })]))).toBeUndefined()
  const refused = new ApiError(400, 'invalid_format', 'Condition 2 has a name of more than 100 characters.', { reason: 'name_too_long', condition: 1 })
  expect(refusalFor(refused)).toEqual({ field: 'conditions', index: 1, text: 'Use a name of 100 characters or fewer.' })
})

test('a condition clones next to itself with its own key', () => {
  const d = draft([cond('title', { value: 'a' }), cond('group', { value: 'b' })])
  const copy = cloneCondition(d, 0)
  expect(copy.conditions.map((c) => c.value)).toEqual(['a', 'a', 'b'])
  expect(new Set(copy.conditions.map((c) => c.key)).size).toBe(3)
})

test('a language is picked from a list, with the original language first, and an unknown one stays', () => {
  expect(newCondition('language').value).toBe('Original')
  const read = (value: string) => fromFormat({ name: 'F', conditions: [{ type: 'language', value }] }).conditions[0]!
  // moss takes any case; the list has one way to write it.
  expect(read('french').value).toBe('French')
  expect(read('original').value).toBe('Original')
  expect(choicesOf(read('French')).map((c) => c.value)).not.toContain('Klingon')
  const odd = read('Klingon')
  expect(choicesOf(odd).at(-1)).toEqual({ value: 'Klingon', label: 'Klingon' })
  expect(toInput(draft([odd])).conditions[0]).toMatchObject({ type: 'language', value: 'Klingon' })
})
