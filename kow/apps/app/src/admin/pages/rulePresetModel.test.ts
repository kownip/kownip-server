import { expect, test } from 'vitest'
import type { Quality } from '../api/queries/qualities'
import type { RulePreset, RulePresetReading } from '../api/queries/rulePresets'
import { startChoices } from './ruleFileModel'
import {
  groupCount, introText, originTip, originWords, presetBody, presetGroups, presetSizes, setFormat, setGroup, sourceText, startPicks, stepsText, takenFormats, unscored,
} from './rulePresetModel'
import { guidePreset } from './testPreset'

const refs = (picks: ReadonlySet<string>) => [...picks].sort()

test('a preset starts with the formats of the profile and the guide\'s choice of its default groups', () => {
  expect(refs(startPicks(guidePreset()))).toEqual(['brdisk', 'lq', 'tier', 'x265'])
})

test('of two formats that exclude each other only the last one taken stays', () => {
  const preset = guidePreset()
  const other = setFormat(preset, startPicks(preset), 'x265-hdr', true)
  expect(refs(other)).toEqual(['brdisk', 'lq', 'tier', 'x265-hdr'])
  expect(groupCount(preset.groups[1]!, other)).toBe('1 of 2')
  expect(refs(setFormat(preset, other, 'x265', true))).toContain('x265')
  expect(refs(setFormat(preset, other, 'x265', true))).not.toContain('x265-hdr')
})

test('a group is taken as the guide takes it, or whole when the guide has no choice, and left whole', () => {
  const preset = guidePreset()
  const [unwanted, , versions] = preset.groups
  const none = setGroup(preset, startPicks(preset), unwanted!, false)
  expect(refs(none)).toEqual(['tier', 'x265'])
  // "Scene" is in the group, but the guide does not take it by itself.
  expect(refs(setGroup(preset, none, unwanted!, true))).toEqual(['brdisk', 'lq', 'tier', 'x265'])
  expect(refs(setGroup(preset, none, versions!, true))).toEqual(['imax', 'remaster', 'tier', 'x265'])
})

test('one request has the taken formats, their scores and their origin, and nothing of the rest', () => {
  const preset = guidePreset()
  const body = presetBody(preset, startPicks(preset), startChoices(preset.reading), true)
  // BR-DISK is here, changed: its score goes to the one here. x265 clashes: it comes under a free name.
  expect(body.formats.map((f) => [f.format.name, f.guide_id])).toEqual([['HD Bluray Tier 01', 'g-tier'], ['LQ (movies)', 'g-lq'], ['x265 (HD) (2)', 'g-x265']])
  expect(body.profiles).toHaveLength(1)
  expect(body.profiles[0]).toMatchObject({ name: 'HD Bluray + WEB', guide_id: 'p-hd', sizes: [{ quality: 'bluray-1080p', min: 50.8 }, { quality: 'webdl-1080p' }] })
  expect(body.profiles[0]!.scores).toEqual([{ format: 'tier', score: 1800 }, { format: 'lq', score: -10000 }, { format: 'f-brdisk', score: -10000 }, { format: 'x265', score: -10000 }])
  expect(presetBody(preset, startPicks(preset), startChoices(preset.reading), false).profiles[0]!.sizes).toEqual([])
  expect(introText(body, 1, false)).toBe('This adds 1 quality profile and 3 custom formats. 1 is already here. Nothing is saved yet. No library uses the profile until you choose it there.')
  expect(introText(body, 1, true)).toContain('Nothing is saved yet. As your first profile it becomes the server default.')
  expect(introText({ ...body, formats: [] }, 4, false)).toContain('All its custom formats are already here.')
})

test('the formats that need a look come first, and the ones with no score are counted for the taken groups', () => {
  const preset = guidePreset()
  const picks = startPicks(preset)
  expect(takenFormats(preset, picks).map((f) => f.ref)).toEqual(['brdisk', 'x265', 'tier', 'lq'])
  expect(unscored(preset, picks)).toBe(2)
  expect(unscored(preset, setGroup(preset, picks, preset.groups[2]!, true))).toBe(3)
})

test('only size limits that differ and have an effect are shown', () => {
  const here = (key: string, min: number, max: number | null): Quality => {
    const limits = { min, preferred: null, max }
    return { key, name: key, title: key, limits, defaults: limits, customized: false } as unknown as Quality
  }
  const sizes = presetSizes(guidePreset(), [here('bluray-1080p', 5, 100), here('webdl-1080p', 12.5, null), here('sdtv', 1, 2)])
  expect(sizes).toEqual([{ key: 'bluray-1080p', name: 'bluray-1080p', changes: [{ label: 'Minimum', from: '5', to: '50.8' }, { label: 'Maximum', from: '100', to: 'Unlimited' }] }])
})

test('the presets of a kind are in the groups and the order of the guide', () => {
  const item = (id: string, kind: RulePreset['kind'], group: string): RulePreset => ({ id, kind, group, name: id, qualities: ['Bluray-1080p'] })
  const groups = presetGroups([item('a', 'movies', 'Standard'), item('b', 'series', 'Standard'), item('c', 'movies', 'Anime'), item('d', 'movies', 'Standard')], 'movies')
  expect(groups.map((g) => [g.name, g.items.map((i) => i.id)])).toEqual([['Standard', ['a', 'd']], ['Anime', ['c']]])
  expect(stepsText({ ...item('a', 'movies', 'S'), qualities: ['1', '2', '3', '4', '5', '6', '7', '8'] })).toBe('1, 2, 3, 4, 5 and 3 more')
})

test('an origin says the guide, a change here and a newer version', () => {
  const origin = { guide: 'trash' as const, commit: 'f814e72ee6956a5d', date: '2026-12-18', changed: true, newer: true }
  expect(originWords(origin)).toEqual(['TRaSH Guides', 'changed here', 'a newer version exists'])
  expect(originWords({ ...origin, changed: false, newer: false })).toEqual(['TRaSH Guides'])
  expect(originWords(null)).toEqual([])
  expect(originTip(origin)).toBe('Added from the TRaSH Guides of Dec 18, 2026. kownip has a newer version now. This one stays as it is.')
  expect(sourceText(guidePreset().source)).toBe('TRaSH Guides, Dec 18, 2026 (f814e72)')
})

test('a preset with nothing left to add still stores its profile', () => {
  const preset: RulePresetReading = { ...guidePreset(), groups: [] }
  preset.reading = { ...preset.reading, formats: preset.reading.formats.map((f) => ({ ...f, state: 'same', existing_id: `id-${f.ref}` })) }
  const body = presetBody(preset, startPicks(preset), startChoices(preset.reading), true)
  expect(body.formats).toEqual([])
  expect(body.profiles[0]!.scores).toHaveLength(preset.reading.formats.length)
})
