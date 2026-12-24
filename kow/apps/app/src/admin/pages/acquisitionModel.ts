/* The Acquisition page's logic with no screen: a quality profile as the editor holds it, the changes the editor
   makes to it, the checks moss repeats, and the size figures. A profile on the wire runs worst first (a later item
   ranks higher). The editor shows the best first, so a draft keeps the items best first and `toInput` reverses them. */
import { ApiError, describeError } from '@kow/shared'
import type { FormatScore } from '../api/queries/formats'
import type { Quality, QualityProfile, QualityProfileInput, QualityProfileSize, SizeLimits } from '../api/queries/qualities'

export interface DraftItem {
  /** The group name. Absent for a step with one quality. */
  name?: string
  /** Quality keys. */
  qualities: string[]
  allowed: boolean
}

export interface Draft {
  name: string
  /** Best first. */
  items: DraftItem[]
  /** The index in `items` of the item that is good enough. */
  cutoff: number
  upgradeAllowed: boolean
  /** The score of each custom format, by format id, as typed. A format with no entry adds nothing. */
  scores: Record<string, string>
  /** The three score limits, as typed. */
  limits: ScoreLimits
  /** The size limits this profile sets, by quality key. A quality with no entry uses the global limits. */
  sizes: Record<string, SizeLimits>
}

/** The score limits as typed: the lowest score taken, the score where upgrades stop (0 for never), and the least
    a better release must add. */
export interface ScoreLimits { min: string; cutoff: string; minUpgrade: string }

export const DEFAULT_LIMITS: ScoreLimits = { min: '0', cutoff: '0', minUpgrade: '1' }
export const MAX_SCORE = 1_000_000

/** What a new profile starts with: the HD qualities allowed, the WEB ones grouped, 1080p WEB as the cutoff. */
const STARTER_GROUPS: Record<string, string[]> = {
  'WEB 1080p': ['webdl-1080p', 'webrip-1080p'],
  'WEB 720p': ['webdl-720p', 'webrip-720p'],
}
const STARTER_ALLOWED = new Set(['hdtv-720p', 'bluray-720p', 'hdtv-1080p', 'bluray-1080p', ...Object.values(STARTER_GROUPS).flat()])

/** A new profile over every quality in the list (`qualities` runs worst first, as moss lists it). */
export function newDraft(qualities: Pick<Quality, 'key'>[]): Draft {
  const items: DraftItem[] = []
  const grouped = new Set<string>()
  for (const { key } of qualities.toReversed()) {
    if (grouped.has(key)) continue
    const group = Object.entries(STARTER_GROUPS).find(([, keys]) => keys.includes(key))
    if (group) {
      group[1].forEach((k) => grouped.add(k))
      items.push({ name: group[0], qualities: group[1], allowed: true })
    } else {
      items.push({ qualities: [key], allowed: STARTER_ALLOWED.has(key) })
    }
  }
  const cutoff = Math.max(0, items.findIndex((i) => i.name === 'WEB 1080p'))
  return { name: '', items, cutoff, upgradeAllowed: true, scores: {}, limits: DEFAULT_LIMITS, sizes: {} }
}

export function fromProfile(profile: QualityProfile): Draft {
  const items = profile.items.map((i) => ({ ...(i.name ? { name: i.name } : {}), qualities: [...i.qualities], allowed: i.allowed })).reverse()
  return {
    name: profile.name,
    items,
    cutoff: items.length - 1 - profile.cutoff,
    upgradeAllowed: profile.upgrade_allowed,
    scores: Object.fromEntries((profile.scores ?? []).map((s) => [s.format, String(s.score)])),
    limits: {
      min: String(profile.formats?.min ?? 0),
      cutoff: String(profile.formats?.cutoff ?? 0),
      minUpgrade: String(profile.formats?.min_upgrade ?? 1),
    },
    sizes: Object.fromEntries((profile.sizes ?? []).map((s) => [s.quality, { min: s.min, preferred: s.preferred, max: s.max }])),
  }
}

export function toInput(draft: Draft): QualityProfileInput {
  return {
    name: draft.name.trim(),
    items: draft.items.toReversed().map((i) => ({ ...(i.name ? { name: i.name.trim() } : {}), qualities: i.qualities, allowed: i.allowed })),
    cutoff: draft.items.length - 1 - draft.cutoff,
    upgrade_allowed: draft.upgradeAllowed,
    formats: { min: Number(draft.limits.min), cutoff: Number(draft.limits.cutoff), min_upgrade: Number(draft.limits.minUpgrade) },
    scores: scoreList(draft.scores),
    sizes: sizeList(draft),
  }
}

/** The size limits that go to moss: one entry per quality of the profile that has its own limits, worst quality first. */
function sizeList(draft: Draft): QualityProfileSize[] {
  const keys = draft.items.toReversed().flatMap((i) => i.qualities)
  return keys.flatMap((quality) => (draft.sizes[quality] ? [{ quality, ...draft.sizes[quality] }] : []))
}

/** Gives a quality its own limits. Limits equal to the global ones are not an override, so they drop it. */
export function setSize(draft: Draft, key: string, limits: SizeLimits, global: SizeLimits): Draft {
  if (sameLimits(limits, global)) return clearSize(draft, key)
  return { ...draft, sizes: { ...draft.sizes, [key]: limits } }
}

/** Returns a quality to the global limits. */
export function clearSize(draft: Draft, key: string): Draft {
  const sizes = { ...draft.sizes }
  delete sizes[key]
  return { ...draft, sizes }
}

/** The scores that have a value, in format order of the map. An empty or zero field adds nothing, so it is left out. */
function scoreList(scores: Draft['scores']): FormatScore[] {
  return Object.entries(scores)
    .filter(([, text]) => text.trim() !== '' && Number(text) !== 0)
    .map(([format, text]) => ({ format, score: Number(text) }))
}

/** Sets the score text of one format. */
export function setScore(draft: Draft, format: string, text: string): Draft {
  return { ...draft, scores: { ...draft.scores, [format]: text } }
}

/** Sets one of the three score limits. */
export function setLimit(draft: Draft, name: keyof ScoreLimits, text: string): Draft {
  return { ...draft, limits: { ...draft.limits, [name]: text } }
}

/** A whole number within the score range, or `undefined`. */
function whole(text: string): number | undefined {
  const t = text.trim()
  if (t === '') return undefined
  const n = Number(t)
  return Number.isInteger(n) && Math.abs(n) <= MAX_SCORE ? n : undefined
}

/** Moves the item at `index` by `delta` places (negative is toward the best). The cutoff stays on its item. */
export function moveItem(draft: Draft, index: number, delta: number): Draft {
  const to = index + delta
  if (to < 0 || to >= draft.items.length || delta === 0) return draft
  const items = [...draft.items]
  const [moved] = items.splice(index, 1)
  items.splice(to, 0, moved!)
  const cutoff = draft.cutoff === index ? to : draft.cutoff >= Math.min(index, to) && draft.cutoff <= Math.max(index, to) ? draft.cutoff - Math.sign(delta) : draft.cutoff
  return { ...draft, items, cutoff }
}

/** Allows or refuses an item. Refusing the cutoff item moves the cutoff to the nearest allowed item, the worse
    one first, so what counted as good enough stays as close as it can. */
export function setAllowed(draft: Draft, index: number, allowed: boolean): Draft {
  const items = draft.items.map((item, i) => (i === index ? { ...item, allowed } : item))
  if (allowed || draft.cutoff !== index) return { ...draft, items }
  const worse = items.findIndex((item, i) => i > index && item.allowed)
  const better = items.map((item, i) => (i < index && item.allowed ? i : -1)).filter((i) => i >= 0).pop()
  return { ...draft, items, cutoff: worse >= 0 ? worse : better ?? index }
}

/** Makes an allowed item the cutoff. */
export function setCutoff(draft: Draft, index: number): Draft {
  return draft.items[index]?.allowed ? { ...draft, cutoff: index } : draft
}

/** Wraps a single quality in a group of its own, named after it (made unique), so that others can be dragged in. */
export function makeGroup(draft: Draft, index: number, nameOf: (key: string) => string): Draft {
  const item = draft.items[index]
  if (!item || item.name !== undefined) return draft
  const taken = new Set(draft.items.flatMap((i) => (i.name === undefined ? [] : [i.name.trim().toLowerCase()])))
  const base = nameOf(item.qualities[0] ?? '')
  let name = base
  for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${base} (${n})`
  return { ...draft, items: draft.items.map((i, at) => (at === index ? { ...i, name } : i)) }
}

/** Splits a group into one item per quality, keeping the order inside it. A cutoff on the group moves to its
    worst quality: a file had to reach the group, and it still has to. */
export function ungroup(draft: Draft, index: number): Draft {
  const group = draft.items[index]
  if (!group || group.name === undefined) return draft
  const singles = group.qualities.map((key) => ({ qualities: [key], allowed: group.allowed }))
  const items = [...draft.items.slice(0, index), ...singles, ...draft.items.slice(index + 1)]
  const cutoff = draft.cutoff > index ? draft.cutoff + singles.length - 1 : draft.cutoff === index ? index + singles.length - 1 : draft.cutoff
  return { ...draft, items, cutoff }
}

/** Where a quality sits: item `item`, and when that item is a group, its `member`-th quality. */
export interface Place { item: number; member?: number }
/** Where a drop goes: before item `at` (the item count is after the last), or into group `item` before its
    `at`-th member. */
export type Drop = { kind: 'item'; at: number } | { kind: 'group'; item: number; at: number }

/** Moves a whole item (a quality or a group) or one quality of a group to a drop. A quality dropped in the list
    becomes an item of its own; one dropped in a group joins it. A group cannot go into a group. A group left with no
    quality is removed. The cutoff stays on its item; when that item goes, it moves to the nearest allowed one. */
export function moveTo(draft: Draft, from: Place, drop: Drop): Draft {
  const src = draft.items[from.item]
  if (!src) return draft
  const key = from.member === undefined ? undefined : src.qualities[from.member]
  if (from.member !== undefined && key === undefined) return draft
  if (drop.kind === 'group') {
    if (draft.items[drop.item]?.name === undefined) return draft
    if (from.member === undefined && src.name !== undefined) return draft
  }

  const slots: (DraftItem | undefined)[] = [...draft.items]
  let moved: DraftItem | undefined
  if (from.member === undefined) {
    slots[from.item] = undefined
    moved = src
  } else {
    const rest = src.qualities.filter((_, i) => i !== from.member)
    slots[from.item] = rest.length > 0 ? { ...src, qualities: rest } : undefined
    moved = { qualities: [key!], allowed: src.allowed }
  }

  if (drop.kind === 'group') {
    const target = slots[drop.item]
    if (!target) return draft
    const at = drop.item === from.item && from.member !== undefined && drop.at > from.member ? drop.at - 1 : drop.at
    const qualities = [...target.qualities]
    qualities.splice(at, 0, moved.qualities[0]!)
    slots[drop.item] = { ...target, qualities }
    moved = undefined
  }

  const items: DraftItem[] = []
  const place = drop.kind === 'item' ? drop.at : -1
  slots.forEach((slot, i) => {
    if (i === place && moved) items.push(moved)
    if (slot) items.push(slot)
  })
  if (place === slots.length && moved) items.push(moved)
  if (items.length === draft.items.length && items.every((item, i) => item === draft.items[i])) return draft

  const kept = from.member === undefined && from.item === draft.cutoff ? moved ?? (drop.kind === 'group' ? slots[drop.item] : undefined) : slots[draft.cutoff]
  const found = kept?.allowed ? items.indexOf(kept) : -1
  const allowed = items.flatMap((item, i) => (item.allowed ? [i] : []))
  const nearest = allowed.sort((a, b) => Math.abs(a - draft.cutoff) - Math.abs(b - draft.cutoff))[0] ?? 0
  return { ...draft, items, cutoff: found >= 0 ? found : nearest }
}

/** Moves a quality inside its group by one place (negative is toward the best). */
export function moveMember(draft: Draft, item: number, member: number, delta: -1 | 1): Draft {
  const count = draft.items[item]?.qualities.length ?? 0
  const to = member + delta
  if (to < 0 || to >= count) return draft
  return moveTo(draft, { item, member }, { kind: 'group', item, at: delta > 0 ? member + 2 : member - 1 })
}

export function renameGroup(draft: Draft, index: number, name: string): Draft {
  return { ...draft, items: draft.items.map((item, i) => (i === index && item.name !== undefined ? { ...item, name } : item)) }
}

export type ProfileField = 'name' | 'items' | 'scores' | 'limits' | 'sizes'
/** A mistake to show: beside `field` when it names one, above the buttons when it does not. `quality` is the key of the
    quality a size mistake is about. */
export interface Problem { field?: ProfileField; text: string; quality?: string }

/** The rules moss checks, so a mistake costs no request. */
export function problemWith(draft: Draft): Problem | undefined {
  if (!draft.name.trim()) return { field: 'name', text: 'Give the profile a name.' }
  if (!draft.items.some((i) => i.allowed)) return { field: 'items', text: 'Allow at least one quality.' }
  const cutoff = draft.items[draft.cutoff]
  if (!cutoff?.allowed) return { field: 'items', text: 'Pick an allowed item as the cutoff.' }
  const names = draft.items.filter((i) => i.name !== undefined).map((i) => (i.name ?? '').trim().toLowerCase())
  if (names.some((n) => !n)) return { field: 'items', text: 'Give each group a name.' }
  if (new Set(names).size !== names.length) return { field: 'items', text: 'Two groups have the same name.' }
  const badScore = Object.values(draft.scores).some((t) => t.trim() !== '' && whole(t) === undefined)
  if (badScore) return { field: 'scores', text: `Use a whole number from -${MAX_SCORE} to ${MAX_SCORE}.` }
  const [min, scoreCutoff, minUpgrade] = [whole(draft.limits.min), whole(draft.limits.cutoff), whole(draft.limits.minUpgrade)]
  if (min === undefined || scoreCutoff === undefined || minUpgrade === undefined) {
    return { field: 'limits', text: `Use a whole number from -${MAX_SCORE} to ${MAX_SCORE}.` }
  }
  if (minUpgrade < 1) return { field: 'limits', text: 'The least upgrade must be 1 or more.' }
  if (scoreCutoff > 0 && scoreCutoff < min) return { field: 'limits', text: 'The cutoff score is below the lowest score.' }
  return undefined
}

/** What moss said, by its code (API.md: branch on the code, never the message). */
export function refusalFor(error: unknown): Problem {
  if (error instanceof ApiError) {
    if (error.code === 'profile_name_taken') return { field: 'name', text: 'Another profile has that name.' }
    if (error.code === 'invalid_profile') {
      const { reason, quality } = (error.details ?? {}) as { reason?: string; quality?: string }
      if (reason === 'size_not_in_profile' || reason === 'duplicate_size' || reason === 'invalid_size') {
        return { field: 'sizes', text: error.message, ...(quality ? { quality } : {}) }
      }
      if (reason === 'empty_name') return { field: 'name', text: 'Give the profile a name.' }
      if (reason === 'bad_group_name' || reason === 'unnamed_group') return { field: 'items', text: 'Give each group its own name.' }
      if (reason === 'duplicate_score' || reason === 'score_too_large') return { field: 'scores', text: error.message }
      if (reason === 'min_upgrade_below_one' || reason === 'score_cutoff_below_min') return { field: 'limits', text: error.message }
      return { field: 'items', text: error.message }
    }
    if (error.code === 'unknown_format') return { field: 'scores', text: 'A format with a score no longer exists. Close the editor and open it again.' }
    if (error.code === 'invalid_size_limits') return { text: error.message }
    if (error.code === 'profile_in_use') return { text: 'Something uses this profile now. Close this and try again.' }
    if (error.code === 'invalid_replacement') return { text: 'The profile you picked is gone. Pick another one.' }
  }
  return { text: describeError(error, '').message }
}

/** A short plain description of what the profile does, shown under the editor. */
export function summary(draft: Draft, nameOf: (key: string) => string): string {
  const label = (item: DraftItem) => item.name ?? nameOf(item.qualities[0] ?? '')
  const allowed = draft.items.filter((i) => i.allowed)
  if (allowed.length === 0) return 'No quality is allowed, so this profile takes nothing.'
  const cutoff = draft.items[draft.cutoff]
  const best = allowed[0]!
  const count = allowed.reduce((n, i) => n + i.qualities.length, 0)
  const scored = Object.values(draft.scores).some((t) => whole(t) !== undefined && Number(t) !== 0)
  const takes = `Takes ${count === 1 ? label(best) : `${count} qualities, up to ${label(best)}`}.`
  if (!cutoff?.allowed) return takes
  if (!draft.upgradeAllowed) return `${takes} Replaces a file with a better quality until it reaches ${label(cutoff)}. Nothing else replaces a file.`
  const then = scored ? 'a repack or a release with a higher format score' : 'a repack or a better format'
  return `${takes} Replaces a file with a better quality until it reaches ${label(cutoff)}, then with ${then}.`
}

// --- size limits -------------------------------------------------------------

const MB_PER_GB = 1024

/** A size in MB as people read it: `850 MB`, `4.2 GB`. */
export function formatMegabytes(mb: number): string {
  if (mb < MB_PER_GB) return `${Math.round(mb)} MB`
  const gb = mb / MB_PER_GB
  return `${gb >= 100 ? Math.round(gb) : Math.round(gb * 10) / 10} GB`
}

/** The size range a quality's limits allow for `minutes` of runtime: `200 MB to 5.9 GB`, `from 200 MB`, or `Any size`. */
export function sizeRange(limits: SizeLimits, minutes: number): string {
  const low = limits.min * minutes
  const high = limits.max === null ? null : limits.max * minutes
  if (high === null) return low > 0 ? `From ${formatMegabytes(low)}` : 'Any size'
  return `${formatMegabytes(low)} to ${formatMegabytes(high)}`
}

/** A limit as the field shows it: a plain number, empty for none. */
export const limitText = (value: number | null) => (value === null || value === 0 ? '' : String(Math.round(value * 100) / 100))

/** Reads the three fields. Empty minimum means 0; empty preferred or maximum means none. `undefined` when a field is
    not a number of 0 or more, or the three are out of order, with the reason. */
export function readLimits(min: string, preferred: string, max: string): { limits: SizeLimits } | { error: string } {
  const read = (text: string): number | null | undefined => {
    const t = text.trim()
    if (t === '') return null
    const n = Number(t)
    return Number.isFinite(n) && n >= 0 ? n : undefined
  }
  const lo = read(min)
  const mid = read(preferred)
  const hi = read(max)
  if (lo === undefined || mid === undefined || hi === undefined) return { error: 'Use a number of 0 or more.' }
  const limits: SizeLimits = { min: lo ?? 0, preferred: mid === 0 ? null : mid, max: hi === 0 ? null : hi }
  if (limits.preferred !== null && limits.min > limits.preferred) return { error: 'The minimum is above the preferred size.' }
  if (limits.max !== null && limits.min > limits.max) return { error: 'The minimum is above the maximum.' }
  if (limits.preferred !== null && limits.max !== null && limits.preferred > limits.max) return { error: 'The preferred size is above the maximum.' }
  return { limits }
}

export const sameLimits = (a: SizeLimits, b: SizeLimits) => a.min === b.min && a.preferred === b.preferred && a.max === b.max

/** One limit as a size for an hour of runtime: `1.8 GB/h`. A preferred size or maximum that is not set reads `Unlimited`; a minimum of 0 reads `0 MB/h`. */
export const perHour = (mb: number | null): string => (mb === null ? 'Unlimited' : `${formatMegabytes(mb * 60)}/h`)

/** The runtimes a limit is spelled out for in its tip, as on Radarr. */
export const TIP_MINUTES = [60, 90, 120]

/** What one limit allows at each runtime in `TIP_MINUTES`, or `none` when the limit is not set. */
export function limitByRuntime(mb: number | null, none: string): string[] {
  if (mb === null || mb === 0) return [none]
  return TIP_MINUTES.map((minutes) => `${minutes} min: ${formatMegabytes(mb * minutes)}`)
}

/** The runtimes the size table shows the range for. */
export const EPISODE_MINUTES = 45
export const FILM_MINUTES = 110

/** The most chips a profile card shows before "Show more". */
export const CARD_CHIP_LIMIT = 6

/** The profiles, A to Z by name, as the cards list them. */
export const byName = <T extends { name: string }>(items: T[]): T[] =>
  items.toSorted((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }))

/** One chip on a profile card: a quality, or a group with the qualities it holds. */
export interface CardChip {
  key: string
  label: string
  /** The qualities of a group; empty for a single quality. */
  members: string[]
  /** The item the profile upgrades until. Only marked when upgrades are allowed. */
  cutoff: boolean
}

/** What a profile card shows: a chip for each allowed item, best first, and how many more `limit` hides. */
export function cardChips(draft: Draft, nameOf: (key: string) => string, expanded: boolean, limit = CARD_CHIP_LIMIT) {
  const all: CardChip[] = draft.items.flatMap((item, index) =>
    item.allowed
      ? [{
          key: item.qualities.join(','),
          label: item.name ?? nameOf(item.qualities[0] ?? ''),
          members: item.name ? item.qualities.map(nameOf) : [],
          cutoff: draft.upgradeAllowed && index === draft.cutoff,
        }]
      : [],
  )
  const shown = expanded || all.length <= limit ? all : all.slice(0, limit)
  return { chips: shown, hidden: all.length - shown.length }
}

/** The status line of a profile card: whether upgrades are on, and the quality the profile upgrades until. */
export function cardStatus(draft: Draft, nameOf: (key: string) => string): { active: boolean; upgrades: string; cutoff?: string } {
  const item = draft.items[draft.cutoff]
  const cutoff = item?.allowed ? item.name ?? nameOf(item.qualities[0] ?? '') : undefined
  return { active: draft.upgradeAllowed, upgrades: draft.upgradeAllowed ? 'Upgrades on' : 'Upgrades off', ...(cutoff ? { cutoff } : {}) }
}

/** A new profile that starts as a copy of `profile`, named "<name> - Copy". */
export function cloneDraft(profile: QualityProfile): Draft {
  return { ...fromProfile(profile), name: `${profile.name} - Copy` }
}

/** One entry of the Move menu of a row: a step up or down, out of its group, or into a group. */
export type MoveChoice = { kind: 'up' } | { kind: 'down' } | { kind: 'out' } | { kind: 'into'; item: number; name: string }

/** The moves open to the row at `from`: up and down while there is room, out of a group for a quality in one, and into
    each other group for a quality (a group cannot go into a group). */
export function moveChoices(draft: Draft, from: Place): MoveChoice[] {
  const src = draft.items[from.item]
  if (!src) return []
  const inGroup = from.member !== undefined
  const index = from.member ?? from.item
  const count = inGroup ? src.qualities.length : draft.items.length
  const choices: MoveChoice[] = []
  if (index > 0) choices.push({ kind: 'up' })
  if (index < count - 1) choices.push({ kind: 'down' })
  if (inGroup) choices.push({ kind: 'out' })
  if (inGroup || src.name === undefined) {
    draft.items.forEach((item, i) => {
      if (i !== from.item && item.name !== undefined) choices.push({ kind: 'into', item: i, name: item.name })
    })
  }
  return choices
}

/** The draft after the row at `from` takes `choice`. */
export function applyMove(draft: Draft, from: Place, choice: MoveChoice): Draft {
  if (choice.kind === 'up' || choice.kind === 'down') {
    const delta = choice.kind === 'up' ? -1 : 1
    return from.member === undefined ? moveItem(draft, from.item, delta) : moveMember(draft, from.item, from.member, delta)
  }
  if (choice.kind === 'out') return moveTo(draft, from, { kind: 'item', at: from.item + 1 })
  return moveTo(draft, from, { kind: 'group', item: choice.item, at: draft.items[choice.item]?.qualities.length ?? 0 })
}

/** Custom formats with a score first, the highest score at the top; the rest follow by name. */
export function sortedFormats<T extends { id: string; name: string }>(formats: T[], scores: Draft['scores']): T[] {
  const score = (id: string) => (scores[id]?.trim() ? Number(scores[id]) || 0 : 0)
  return formats.toSorted((a, b) => score(b.id) - score(a.id) || a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }))
}
