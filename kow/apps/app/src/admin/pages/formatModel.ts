/* The custom format editor's logic with no screen: a format as the editor holds it (every field is text, as typed),
   the changes the editor makes, the checks moss repeats, and the plain-language line for a condition. */
import { ApiError, describeError } from '@kow/shared'
import type { CustomFormat, CustomFormatInput, FormatCondition } from '../api/queries/formats'
import { LANGUAGE_CHOICES } from './releaseLanguages'

export type ConditionType = FormatCondition['type']
type SourceKey = Extract<FormatCondition, { type: 'source' }>['value']
type ModifierKey = Extract<FormatCondition, { type: 'modifier' }>['value']
type ReleaseTypeKey = Extract<FormatCondition, { type: 'release_type' }>['value']

/** How a condition type is entered: a regular expression, free text, a pick from a list, a whole number, or two
    bounds. */
export type Entry = 'pattern' | 'text' | 'choice' | 'number' | 'range'

interface TypeInfo {
  type: ConditionType
  /** The name in the type picker and in a sentence about the format. */
  label: string
  entry: Entry
  /** What the field is called. */
  field: string
  choices?: { value: string; label: string }[]
  placeholder?: string
  /** A line under the field. */
  hint?: string
  /** The unit shown after a range field. */
  unit?: string
}

const SOURCES = [
  ['web-dl', 'WEB-DL'], ['webrip', 'WEBRip'], ['bluray', 'Blu-ray'], ['hdtv', 'HDTV'], ['sdtv', 'SDTV'], ['dvd', 'DVD'],
  ['screener', 'Screener'], ['regional', 'Regional'], ['telecine', 'Telecine'], ['telesync', 'Telesync'],
  ['workprint', 'Workprint'], ['cam', 'CAM'], ['unknown', 'Unknown'],
] as const
const MODIFIERS = [['none', 'None'], ['remux', 'Remux'], ['br-disk', 'Blu-ray disc image'], ['dvd-r', 'DVD-R'], ['raw-hd', 'Raw HD']] as const
const RELEASE_TYPES = [['single_episode', 'Single Episode'], ['multi_episode', 'Several Episodes'], ['season_pack', 'Season Pack']] as const

const choices = (list: readonly (readonly [string, string])[]) => list.map(([value, label]) => ({ value, label }))

/** Every condition type, in the order the picker lists them. */
export const TYPES: TypeInfo[] = [
  { type: 'title', label: 'Release Title', entry: 'pattern', field: 'Pattern', placeholder: 'for example \\bHDR10\\b' },
  { type: 'group', label: 'Release Group', entry: 'pattern', field: 'Pattern', placeholder: 'for example ^(group1|group2)$' },
  { type: 'edition', label: 'Edition', entry: 'pattern', field: 'Pattern', placeholder: "for example director'?s cut" },
  { type: 'language', label: 'Language', entry: 'choice', field: 'Language', choices: LANGUAGE_CHOICES.map((name) => ({ value: name, label: name })),
    hint: 'Original is the original language of the title. A release that names no language counts as one in that language.' },
  { type: 'source', label: 'Source', entry: 'choice', field: 'Source', choices: choices(SOURCES) },
  { type: 'resolution', label: 'Resolution', entry: 'number', field: 'Lines', placeholder: '1080' },
  { type: 'modifier', label: 'Modifier', entry: 'choice', field: 'Modifier', choices: choices(MODIFIERS) },
  { type: 'size', label: 'Size', entry: 'range', field: 'Size', unit: 'GB' },
  { type: 'year', label: 'Year', entry: 'range', field: 'Year' },
  { type: 'indexer_flag', label: 'Indexer Flag', entry: 'text', field: 'Flag', placeholder: 'for example freeleech' },
  { type: 'release_type', label: 'Release Type', entry: 'choice', field: 'Type', choices: choices(RELEASE_TYPES) },
]

export const typeInfo = (type: ConditionType): TypeInfo => TYPES.find((t) => t.type === type)!

export interface DraftCondition {
  /** A key for the list; it is not sent. */
  key: number
  type: ConditionType
  /** The pattern, text, picked choice or number. */
  value: string
  /** The bounds of a range, as typed. */
  min: string
  max: string
  negate: boolean
  required: boolean
  /** An optional name for the person who edits the format. It does not change a match. */
  name: string
}

/** The longest condition name moss takes. */
export const MAX_CONDITION_NAME = 100

export interface Draft {
  name: string
  /** Put the format's name in file names. Kept as moss sent it; the editor has no switch for it yet. */
  includeInName?: boolean
  conditions: DraftCondition[]
}

let nextKey = 1

/** A new condition of `type`, with the first choice picked where the type is a pick. */
export function newCondition(type: ConditionType): DraftCondition {
  const first = typeInfo(type).choices?.[0]?.value ?? ''
  return { key: nextKey++, type, value: first, min: '', max: '', negate: false, required: false, name: '' }
}

export const newDraft = (): Draft => ({ name: '', conditions: [newCondition('title')] })

export function fromFormat(format: CustomFormatInput): Draft {
  return {
    name: format.name,
    includeInName: format.include_in_name,
    conditions: format.conditions.map((c): DraftCondition => {
      const base = { key: nextKey++, type: c.type, value: '', min: '', max: '', negate: c.negate ?? false, required: c.required ?? false, name: c.name ?? '' }
      switch (c.type) {
        case 'size': return { ...base, min: c.min_gb === undefined ? '' : String(c.min_gb), max: c.max_gb === undefined ? '' : String(c.max_gb) }
        case 'year': return { ...base, min: c.min === undefined ? '' : String(c.min), max: c.max === undefined ? '' : String(c.max) }
        case 'resolution': return { ...base, value: String(c.value) }
        case 'title': case 'group': case 'edition': return { ...base, value: c.pattern }
        // moss does not look at the case of a language, and the list has one way to write it.
        case 'language': return { ...base, value: LANGUAGE_CHOICES.find((name) => name.toLowerCase() === c.value.toLowerCase()) ?? c.value }
        default: return { ...base, value: c.value }
      }
    }),
  }
}

/** A bound as typed: `undefined` when empty, `null` when it is not a number of 0 or more. */
function bound(text: string): number | undefined | null {
  const t = text.trim()
  if (t === '') return undefined
  const n = Number(t)
  return Number.isFinite(n) && n >= 0 ? n : null
}

/** The condition as moss takes it. Call it only for a draft with no problem. */
export function toCondition(c: DraftCondition): FormatCondition {
  const name = c.name.trim()
  const flags = { ...(name ? { name } : {}), negate: c.negate, required: c.required }
  const value = c.value.trim()
  switch (c.type) {
    case 'title': case 'group': case 'edition': return { type: c.type, pattern: value, ...flags }
    case 'resolution': return { type: 'resolution', value: Number(value), ...flags }
    case 'size': {
      const [min, max] = [bound(c.min), bound(c.max)]
      return { type: 'size', ...(min === undefined || min === null ? {} : { min_gb: min }), ...(max === undefined || max === null ? {} : { max_gb: max }), ...flags }
    }
    case 'year': {
      const [min, max] = [bound(c.min), bound(c.max)]
      return { type: 'year', ...(min === undefined || min === null ? {} : { min }), ...(max === undefined || max === null ? {} : { max }), ...flags }
    }
    case 'source': return { type: 'source', value: value as SourceKey, ...flags }
    case 'modifier': return { type: 'modifier', value: value as ModifierKey, ...flags }
    case 'release_type': return { type: 'release_type', value: value as ReleaseTypeKey, ...flags }
    case 'language': return { type: 'language', value, ...flags }
    case 'indexer_flag': return { type: 'indexer_flag', value, ...flags }
  }
}

export const toInput = (draft: Draft): CustomFormatInput => ({ name: draft.name.trim(), include_in_name: draft.includeInName ?? false, conditions: draft.conditions.map(toCondition) })

export const MAX_CONDITIONS = 200

/** `index` is the condition at fault, when one is. */
export interface Problem { field?: 'name' | 'conditions'; index?: number; text: string }

/** The rules moss checks that need no regular expression engine, so a mistake costs no request. */
export function problemWith(draft: Draft): Problem | undefined {
  if (!draft.name.trim()) return { field: 'name', text: 'Give the format a name.' }
  if (draft.conditions.length === 0) return { field: 'conditions', text: 'Add at least one condition.' }
  for (const [index, c] of draft.conditions.entries()) {
    const info = typeInfo(c.type)
    if (c.name.trim().length > MAX_CONDITION_NAME) return { field: 'conditions', index, text: `Use a name of ${MAX_CONDITION_NAME} characters or fewer.` }
    if (info.entry === 'range') {
      const [min, max] = [bound(c.min), bound(c.max)]
      if (min === undefined && max === undefined) return { field: 'conditions', index, text: 'Give a first or a last value.' }
      if (min === null || max === null) return { field: 'conditions', index, text: 'Use a number of 0 or more.' }
      if (min !== undefined && max !== undefined && min > max) return { field: 'conditions', index, text: 'The first value is above the last.' }
    } else if (info.entry === 'number') {
      const n = Number(c.value)
      if (!Number.isInteger(n) || n < 1) return { field: 'conditions', index, text: 'Use a whole number above 0.' }
    } else if (!c.value.trim()) {
      return { field: 'conditions', index, text: `Give a ${info.field.toLowerCase()}.` }
    }
  }
  return undefined
}

/** What moss said, by its code (API.md: branch on the code, never the message). */
export function refusalFor(error: unknown): Problem {
  if (error instanceof ApiError) {
    if (error.code === 'format_name_taken') return { field: 'name', text: 'Another format has that name.' }
    if (error.code === 'invalid_format') {
      const details = error.details as { reason?: string; condition?: number | null } | undefined
      if (details?.reason === 'empty_name') return { field: 'name', text: 'Give the format a name.' }
      if (details?.reason === 'name_too_long' && typeof details.condition === 'number') return { field: 'conditions', index: details.condition, text: `Use a name of ${MAX_CONDITION_NAME} characters or fewer.` }
      if (typeof details?.condition === 'number') return { field: 'conditions', index: details.condition, text: error.message.replace(/^Condition \d+ /, '') }
      return { field: 'conditions', text: error.message }
    }
  }
  return { text: describeError(error, '').message }
}

/** One condition as a short phrase: `Release title matches dts (must match)`. */
export function describe(c: DraftCondition): string {
  const info = typeInfo(c.type)
  const value = c.value.trim()
  const pick = info.choices?.find((x) => x.value === value)?.label ?? value
  let what: string
  switch (info.entry) {
    case 'pattern': what = `${c.negate ? "doesn't match" : 'matches'} ${value}`; break
    case 'range': {
      const unit = info.unit ? ` ${info.unit}` : ''
      const [lo, hi] = [c.min.trim(), c.max.trim()]
      const span = lo && hi ? `${lo} to ${hi}${unit}` : lo ? `${lo}${unit} or more` : `${hi}${unit} or less`
      what = `${c.negate ? 'is not' : 'is'} ${span}`
      break
    }
    default: what = `${c.negate ? 'is not' : 'is'} ${pick}`
  }
  return `${info.label} ${what}${c.required ? ' (required)' : ''}`
}

/** The whole format in one line for the list: the conditions, joined. */
export function summary(draft: Draft): string {
  if (draft.conditions.length === 0) return 'No conditions.'
  return draft.conditions.map(describe).join('; ') + '.'
}

/** The plain rule a format follows, for the editor: the conditions of one type are alternatives, the types all
    have to hold. */
export function ruleText(draft: Draft): string {
  const types = new Set(draft.conditions.map((c) => c.type))
  if (draft.conditions.length < 2) return 'A release matches when this condition holds.'
  if (types.size === draft.conditions.length) return 'A release matches when every condition holds.'
  if (types.size === 1) return 'A release matches when any one condition holds, and every required one holds.'
  return 'Conditions of one type are alternatives: one must hold, and every required one. A release matches when each type holds.'
}

// --- edits -------------------------------------------------------------------

export function removeCondition(draft: Draft, index: number): Draft {
  return { ...draft, conditions: draft.conditions.filter((_, i) => i !== index) }
}

/** Changes one condition's fields. */
export function updateCondition(draft: Draft, index: number, patch: Partial<Omit<DraftCondition, 'key' | 'type'>>): Draft {
  return { ...draft, conditions: draft.conditions.map((c, i) => (i === index ? { ...c, ...patch } : c)) }
}

/** Changes a condition's type. Its value and bounds are cleared, because they mean something else now; the two
    switches stay. */
export function setType(draft: Draft, index: number, type: ConditionType): Draft {
  if (draft.conditions[index]?.type === type) return draft
  return {
    ...draft,
    conditions: draft.conditions.map((c, i) => (i === index && c.type !== type ? { ...newCondition(type), key: c.key, negate: c.negate, required: c.required, name: c.name } : c)),
  }
}

/** What a condition looks for, with no type and no switches: the pattern, the pick, the number or the range. This
    is the name of its card. */
export function conditionValue(c: DraftCondition): string {
  const info = typeInfo(c.type)
  const value = c.value.trim()
  if (info.entry === 'range') {
    const unit = info.unit ? ` ${info.unit}` : ''
    const [lo, hi] = [c.min.trim(), c.max.trim()]
    return lo && hi ? `${lo} to ${hi}${unit}` : lo ? `${lo}${unit} or more` : `${hi}${unit} or less`
  }
  return info.choices?.find((x) => x.value === value)?.label ?? value
}

/** What a picked condition can be. A value that is not in the list (a language kownip does not read) stays as it is. */
export function choicesOf(c: DraftCondition): { value: string; label: string }[] {
  const list = typeInfo(c.type).choices ?? []
  return !c.value || list.some((x) => x.value === c.value) ? list : [...list, { value: c.value, label: c.value }]
}

/** The name of a condition's card and chip: the name the person gave it, else what it looks for, else its type. */
export const conditionTitle = (c: DraftCondition): string => c.name.trim() || conditionValue(c) || typeInfo(c.type).label

/** Adds a copy of the condition at `index` right after it. */
export function cloneCondition(draft: Draft, index: number): Draft {
  const source = draft.conditions[index]
  if (!source || draft.conditions.length >= MAX_CONDITIONS) return draft
  const conditions = [...draft.conditions]
  conditions.splice(index + 1, 0, { ...source, key: nextKey++ })
  return { ...draft, conditions }
}

/** A new format that starts as a copy of `format`, named "<name> - Copy". */
export function cloneFormat(format: CustomFormat): Draft {
  return { ...fromFormat(format), name: `${format.name} - Copy` }
}
