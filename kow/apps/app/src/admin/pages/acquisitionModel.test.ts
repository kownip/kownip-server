import { expect, test } from 'vitest'
import { ApiError, NetworkError } from '@kow/shared'
import type { QualityProfile } from '../api/queries/qualities'
import {
  cardStatus, cloneDraft, DEFAULT_LIMITS, fromProfile, makeGroup, applyMove, sortedFormats, moveMember, moveTo, newDraft, problemWith, readLimits,
  refusalFor, renameGroup, setAllowed, setCutoff, setLimit, setScore, setSize, clearSize, summary, toInput, ungroup, type Draft,
} from './acquisitionModel'

const names: Record<string, string> = { a: 'A', b: 'B', c: 'C', d: 'D' }
const nameOf = (key: string) => names[key] ?? key
/** Best first: a, b, c, d. The cutoff is b. */
const draft = (over: Partial<Draft> = {}): Draft => ({
  name: 'P',
  items: ['a', 'b', 'c', 'd'].map((key) => ({ qualities: [key], allowed: true })),
  cutoff: 1,
  upgradeAllowed: true,
  scores: {},
  limits: DEFAULT_LIMITS,
  sizes: {},
  ...over,
})
const order = (d: Draft) => d.items.map((i) => i.qualities.join('+')).join(' ')

test('the cutoff can only be an allowed item', () => {
  const d = setAllowed(draft(), 3, false)
  expect(setCutoff(d, 3).cutoff).toBe(1)
  expect(setCutoff(d, 0).cutoff).toBe(0)
})

/** a, then the group G (b, c), then d. The cutoff is a. */
const grouped = (over: Partial<Draft> = {}): Draft =>
  draft({ items: [{ qualities: ['a'], allowed: true }, { name: 'G', qualities: ['b', 'c'], allowed: true }, { qualities: ['d'], allowed: true }], cutoff: 0, ...over })

test('a quality becomes a group of its own, named after it; ungrouping splits a group again', () => {
  const made = makeGroup(draft(), 1, nameOf)
  expect(order(made)).toBe('a b c d')
  expect(made.items[1]).toEqual({ name: 'B', qualities: ['b'], allowed: true })
  expect(makeGroup(made, 1, nameOf)).toBe(made)
  const again = makeGroup(makeGroup(draft(), 1, nameOf), 0, (key) => (key === 'a' ? 'b' : key))
  expect(again.items[0]!.name).toBe('b (2)')
  const split = ungroup(grouped(), 1)
  expect(order(split)).toBe('a b c d')
  expect(ungroup(draft(), 0)).toEqual(draft())
  expect(ungroup(made, 1).items[1]).toEqual({ qualities: ['b'], allowed: true })
})

test('moveTo moves a quality between groups, and drops a group that has none left', () => {
  const two = draft({
    items: [{ name: 'X', qualities: ['a'], allowed: true }, { name: 'Y', qualities: ['b', 'c'], allowed: false }, { qualities: ['d'], allowed: true }],
    cutoff: 0,
  })
  const moved = moveTo(two, { item: 0, member: 0 }, { kind: 'group', item: 1, at: 2 })
  expect(moved.items.map((i) => i.name)).toEqual(['Y', undefined])
  expect(order(moved)).toBe('b+c+a d')
  expect(moved.cutoff).toBe(1)
  expect(moveTo(two, { item: 0, member: 0 }, { kind: 'group', item: 0, at: 0 })).toBe(two)
})

test('moveTo refuses a group inside a group, or a drop into a single quality', () => {
  const d = grouped()
  expect(moveTo(d, { item: 1 }, { kind: 'group', item: 1, at: 0 })).toBe(d)
  expect(moveTo(d, { item: 0 }, { kind: 'group', item: 2, at: 0 })).toBe(d)
  expect(moveTo(d, { item: 9 }, { kind: 'item', at: 0 })).toBe(d)
})

test('the cutoff stays on its item when it moves, and falls to the nearest allowed item when it cannot', () => {
  expect(moveTo(draft({ cutoff: 1 }), { item: 1 }, { kind: 'item', at: 4 }).cutoff).toBe(3)
  expect(moveTo(draft({ cutoff: 3 }), { item: 0 }, { kind: 'item', at: 4 }).cutoff).toBe(2)
  expect(moveTo(draft({ cutoff: 0 }), { item: 3 }, { kind: 'item', at: 0 }).cutoff).toBe(1)
  expect(moveTo(grouped({ cutoff: 1 }), { item: 1, member: 0 }, { kind: 'item', at: 0 }).cutoff).toBe(2)
  const closed = grouped({ cutoff: 0, items: grouped().items.map((i, n) => (n === 1 ? { ...i, allowed: false } : i)) })
  expect(moveTo(closed, { item: 0 }, { kind: 'group', item: 1, at: 0 }).cutoff).toBe(1)
})

test('moveMember moves a quality inside its group by one place', () => {
  expect(moveMember(grouped(), 1, 0, 1).items[1]!.qualities).toEqual(['c', 'b'])
  expect(moveMember(grouped(), 1, 1, -1).items[1]!.qualities).toEqual(['c', 'b'])
  expect(moveMember(grouped(), 1, 0, -1)).toEqual(grouped())
  expect(moveMember(grouped(), 1, 1, 1)).toEqual(grouped())
})

test('problemWith names the first mistake and the field it belongs to', () => {
  expect(problemWith(draft())).toBeUndefined()
  expect(problemWith(draft({ name: '  ' }))).toMatchObject({ field: 'name' })
  const none = draft({ items: draft().items.map((i) => ({ ...i, allowed: false })) })
  expect(problemWith(none)).toMatchObject({ field: 'items', text: 'Allow at least one quality.' })
  const bad = setAllowed(draft(), 1, false)
  expect(problemWith({ ...bad, cutoff: 1 })).toMatchObject({ field: 'items', text: 'Pick an allowed item as the cutoff.' })
  const blank = renameGroup(grouped(), 1, ' ')
  expect(problemWith(blank)).toMatchObject({ field: 'items', text: 'Give each group a name.' })
  const twins = makeGroup(grouped(), 2, nameOf)
  expect(problemWith(renameGroup(renameGroup(twins, 1, 'Same'), 2, 'same'))).toMatchObject({ text: 'Two groups have the same name.' })
})

test('moss refusals map to the field they name', () => {
  const refuse = (code: string, details?: unknown) => refusalFor(new ApiError(400, code, 'message', details))
  expect(refuse('profile_name_taken')).toEqual({ field: 'name', text: 'Another profile has that name.' })
  expect(refuse('invalid_profile', { reason: 'empty_name' }).field).toBe('name')
  expect(refuse('invalid_profile', { reason: 'unnamed_group' }).field).toBe('items')
  expect(refuse('invalid_profile', { reason: 'cutoff_not_allowed' })).toEqual({ field: 'items', text: 'message' })
  expect(refuse('something_else').field).toBeUndefined()
  expect(refusalFor(new NetworkError('Failed to fetch')).text).toMatch(/Can't reach the server/)
})

test('the summary says what the profile takes and when it replaces a file', () => {
  expect(summary(draft(), nameOf)).toBe('Takes 4 qualities, up to A. Replaces a file with a better quality until it reaches B, then with a repack or a better format.')
  expect(summary(draft({ upgradeAllowed: false }), nameOf)).toContain('Nothing else replaces a file.')
  const one = draft({ items: [{ qualities: ['a'], allowed: true }], cutoff: 0 })
  expect(summary(one, nameOf)).toBe('Takes A. Replaces a file with a better quality until it reaches A, then with a repack or a better format.')
  const none = draft({ items: [{ qualities: ['a'], allowed: false }], cutoff: 0 })
  expect(summary(none, nameOf)).toBe('No quality is allowed, so this profile takes nothing.')
})

test('size fields read to limits, or say why not', () => {
  expect(readLimits('4', '30', '120')).toEqual({ limits: { min: 4, preferred: 30, max: 120 } })
  expect(readLimits('', '', '')).toEqual({ limits: { min: 0, preferred: null, max: null } })
  expect(readLimits('4', '0', '0')).toEqual({ limits: { min: 4, preferred: null, max: null } })
  expect(readLimits('x', '', '')).toEqual({ error: 'Use a number of 0 or more.' })
  expect(readLimits('-1', '', '')).toEqual({ error: 'Use a number of 0 or more.' })
  expect(readLimits('50', '30', '')).toEqual({ error: 'The minimum is above the preferred size.' })
  expect(readLimits('50', '', '40')).toEqual({ error: 'The minimum is above the maximum.' })
  expect(readLimits('1', '50', '40')).toEqual({ error: 'The preferred size is above the maximum.' })
})

test('scores and score limits read from the wire, edit as text and write back as numbers', () => {
  const wire = {
    id: 'p1', name: 'HD', created_at: '', updated_at: '', cutoff: 0, upgrade_allowed: true,
    items: [{ qualities: ['a'], allowed: true }],
    formats: { min: -50, cutoff: 200, min_upgrade: 5 },
    scores: [{ format: 'f1', score: 100 }, { format: 'f2', score: -30 }],
  } as QualityProfile
  const d = fromProfile(wire)
  expect(d.scores).toEqual({ f1: '100', f2: '-30' })
  expect(d.limits).toEqual({ min: '-50', cutoff: '200', minUpgrade: '5' })
  expect(toInput(d).scores).toEqual(wire.scores)
  expect(toInput(d).formats).toEqual(wire.formats)
  // An empty or zero field adds nothing, so it is not sent; an edit replaces one score only.
  const edited = setScore(setScore(setScore(d, 'f1', ''), 'f2', '0'), 'f3', '7')
  expect(toInput(edited).scores).toEqual([{ format: 'f3', score: 7 }])
  expect(toInput(setLimit(d, 'minUpgrade', '9')).formats?.min_upgrade).toBe(9)
  // A profile from before scores existed reads with none.
  const old = fromProfile({ ...wire, scores: undefined, formats: undefined } as unknown as QualityProfile)
  expect(old.scores).toEqual({})
  expect(old.limits).toEqual(DEFAULT_LIMITS)
})

test('problemWith checks the scores and the three limits', () => {
  const ok = draft()
  expect(problemWith(setScore(ok, 'f', '-1000000'))).toBeUndefined()
  expect(problemWith(setScore(ok, 'f', ''))).toBeUndefined()
  for (const text of ['x', '1.5', '1000001', '-1000001']) {
    expect(problemWith(setScore(ok, 'f', text))).toMatchObject({ field: 'scores' })
  }
  expect(problemWith(setLimit(ok, 'min', '-50'))).toBeUndefined()
  expect(problemWith(setLimit(ok, 'min', ''))).toMatchObject({ field: 'limits' })
  expect(problemWith(setLimit(ok, 'cutoff', 'x'))).toMatchObject({ field: 'limits' })
  expect(problemWith(setLimit(ok, 'minUpgrade', '0'))).toMatchObject({ field: 'limits', text: 'The least upgrade must be 1 or more.' })
  const floor = setLimit(setLimit(ok, 'min', '50'), 'cutoff', '10')
  expect(problemWith(floor)).toMatchObject({ field: 'limits', text: 'The cutoff score is below the lowest score.' })
  expect(problemWith(setLimit(floor, 'cutoff', '0'))).toBeUndefined()
  expect(problemWith(setLimit(floor, 'cutoff', '50'))).toBeUndefined()
})

test('moss refusals about scores map to the scores or the limits', () => {
  const refuse = (code: string, details?: unknown) => refusalFor(new ApiError(400, code, 'message', details))
  expect(refuse('invalid_profile', { reason: 'duplicate_score' }).field).toBe('scores')
  expect(refuse('invalid_profile', { reason: 'score_too_large' }).field).toBe('scores')
  expect(refuse('invalid_profile', { reason: 'min_upgrade_below_one' }).field).toBe('limits')
  expect(refuse('invalid_profile', { reason: 'score_cutoff_below_min' }).field).toBe('limits')
  expect(refuse('unknown_format', { field: 'scores', format: 'x' }).field).toBe('scores')
})

test('the summary names format scores when a profile has any', () => {
  const scored = setScore(draft(), 'f', '50')
  expect(summary(scored, nameOf)).toContain('then with a repack or a release with a higher format score.')
  expect(summary(setScore(draft(), 'f', '0'), nameOf)).toContain('then with a repack or a better format.')
})

test('the card status names the upgrade state and the cutoff quality', () => {
  expect(cardStatus(draft(), nameOf)).toEqual({ active: true, upgrades: 'Upgrades on', cutoff: 'B' })
  expect(cardStatus(draft({ upgradeAllowed: false }), nameOf)).toEqual({ active: false, upgrades: 'Upgrades Off', cutoff: 'B' })
  const blocked = draft({ items: [{ qualities: ['a'], allowed: false }], cutoff: 0 })
  expect(cardStatus(blocked, nameOf).cutoff).toBeUndefined()
})

test('applying a move step, out of a group, or into a group changes the order', () => {
  const d = draft({
    items: [
      { qualities: ['a'], allowed: true },
      { name: 'G', qualities: ['b', 'c'], allowed: true },
      { qualities: ['d'], allowed: true },
    ],
  })
  expect(order(applyMove(d, { item: 0 }, { kind: 'down' }))).toBe('b+c a d')
  expect(order(applyMove(d, { item: 1, member: 1 }, { kind: 'out' }))).toBe('a b c d')
  expect(order(applyMove(d, { item: 2 }, { kind: 'into', item: 1, name: 'G' }))).toBe('a b+c+d')
  expect(order(applyMove(d, { item: 0 }, { kind: 'into', item: 1, name: 'G' }))).toBe('b+c+a d')
})

test('formats sort by score, then by name', () => {
  const formats = [{ id: 'x', name: 'Xa' }, { id: 'y', name: 'Ya' }, { id: 'z', name: 'Za' }, { id: 'w', name: 'Wa' }]
  expect(sortedFormats(formats, { y: '5', z: '-3', x: '5' }).map((f) => f.id)).toEqual(['x', 'y', 'w', 'z'])
})

test('size limits of a profile are read, kept through a save, set, and cleared', () => {
  const wire: QualityProfile = {
    id: 'p1', name: 'HD', created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-01T00:00:00Z', cutoff: 1, upgrade_allowed: true,
    items: [{ qualities: ['b'], allowed: true }, { qualities: ['a'], allowed: true }],
    formats: { min: 0, cutoff: 0, min_upgrade: 1 }, scores: [],
    sizes: [{ quality: 'a', min: 1, preferred: null, max: 9 }], origin: null,
  }
  const d = fromProfile(wire)
  expect(d.sizes).toEqual({ a: { min: 1, preferred: null, max: 9 } })
  // A save sends the limits again, so a profile edit does not erase them.
  expect(toInput(d).sizes).toEqual(wire.sizes)
  expect(toInput(cloneDraft(wire)).sizes).toEqual(wire.sizes)
  // A profile from an older moss has none.
  expect(fromProfile({ ...wire, sizes: undefined } as unknown as QualityProfile).sizes).toEqual({})

  const global = { min: 2, preferred: 5, max: 20 }
  const set = setSize(d, 'b', { min: 3, preferred: null, max: 30 }, global)
  expect(toInput(set).sizes).toEqual([
    { quality: 'b', min: 3, preferred: null, max: 30 },
    { quality: 'a', min: 1, preferred: null, max: 9 },
  ])
  // Limits equal to the global ones are no override.
  expect(setSize(set, 'b', global, global).sizes).toEqual({ a: { min: 1, preferred: null, max: 9 } })
  expect(clearSize(set, 'b').sizes).toEqual(d.sizes)
  expect(toInput(clearSize(clearSize(set, 'b'), 'a')).sizes).toEqual([])
  expect(newDraft([{ key: 'a' }]).sizes).toEqual({})
})

test('a size refusal from moss names its quality', () => {
  const refused = (reason: string, quality?: string) =>
    refusalFor(new ApiError(400, 'invalid_profile', 'Too big.', { reason, ...(quality ? { quality } : {}) }))
  expect(refused('invalid_size', 'sdtv')).toEqual({ field: 'sizes', text: 'Too big.', quality: 'sdtv' })
  expect(refused('duplicate_size', 'sdtv').field).toBe('sizes')
  expect(refused('size_not_in_profile', 'cam').quality).toBe('cam')
})
