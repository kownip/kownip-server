/* The logic of the import and export dialogs with no screen: what a person can choose for each item of a file, and the
   request those choices make. moss reads the file and translates it (`readRuleFile`). */
import { ApiError, describeError, titleCase } from '@kow/shared'
import type { SizeLimits } from '../api/queries/qualities'
import type { RuleFileFormat, RuleFileKind, RuleFileQuality, RuleFileReading, RuleImportInput } from '../api/queries/ruleFiles'
import { limitText } from './acquisitionModel'

export const WORDS: Record<RuleFileKind, { one: string; many: string }> = {
  'custom-formats': { one: 'custom format', many: 'custom formats' },
  'quality-profiles': { one: 'quality profile', many: 'quality profiles' },
  'quality-definitions': { one: 'quality', many: 'qualities' },
}

/** A short file of each kind, as kownip writes it (`RuleFile` in the API), for the empty box of the import. */
export const EXAMPLES: Record<RuleFileKind, string> = {
  'custom-formats': `{
  "kownip": "custom-formats",
  "version": 1,
  "formats": [
    {
      "name": "Remux",
      "conditions": [
        { "type": "title", "pattern": "remux" }
      ]
    }
  ]
}`,
  'quality-profiles': `{
  "kownip": "quality-profiles",
  "version": 1,
  "profiles": [
    {
      "name": "HD",
      "items": [
        { "qualities": ["webdl-1080p"], "allowed": true }
      ],
      "cutoff": 0,
      "upgrade_allowed": true
    }
  ]
}`,
  'quality-definitions': `{
  "kownip": "quality-definitions",
  "version": 1,
  "qualities": [
    {
      "quality": "webdl-1080p",
      "title": "WEBDL-1080p",
      "min": 4,
      "preferred": 30,
      "max": 120
    }
  ]
}`,
}

export const plural = (n: number, kind: RuleFileKind) => `${n} ${n === 1 ? WORDS[kind].one : WORDS[kind].many}`

/** What happens with a format of the file: it is added, the one here with its name is used, or it is left out. */
export type FormatChoice = 'add' | 'here' | 'skip'

export interface Choices {
  /** By the format's `ref`. Nothing yet: a person has to pick. */
  formats: Record<string, FormatChoice | undefined>
  /** By the place of the profile in the file. */
  profiles: { add: boolean; name: string }[]
}

/** What a person can pick for a format, the first one being what happens with no pick. Empty: there is no choice. */
export function formatChoices(kind: RuleFileKind, format: RuleFileFormat): { value: FormatChoice; label: string }[] {
  if (format.state === 'clash') {
    const here = { value: 'here', label: 'Use the One Here' } as const
    const add = { value: 'add', label: `Add as “${format.free_name}”` } as const
    // The scores of a preset are made for its own formats, so it brings them.
    return format.guide_id ? [add, here] : [here, add]
  }
  // A profile brings the formats it scores, so a new one is left out only when its meaning changes.
  if (format.state === 'new' && (kind === 'custom-formats' || format.needs_choice)) {
    return [
      { value: 'add', label: format.needs_choice ? 'Add As Translated' : 'Add' },
      { value: 'skip', label: 'Leave Out' },
    ]
  }
  return []
}

export function startChoices(reading: RuleFileReading): Choices {
  return {
    formats: Object.fromEntries(reading.formats.map((f) => [f.ref,
      f.state === 'left_out' ? 'skip' : f.state === 'new' && f.needs_choice ? undefined : f.state === 'new' ? 'add' : formatChoices(reading.kind, f)[0]?.value ?? 'here'])),
    profiles: reading.profiles.map((p) => ({ add: !!p.profile, name: p.profile?.name ?? p.name })),
  }
}

/** The formats a person still has to decide on. */
export const undecided = (reading: RuleFileReading, choices: Choices): RuleFileFormat[] =>
  reading.formats.filter((f) => choices.formats[f.ref] === undefined)

/** The format as it is added: under a free name when its own is taken here. */
export function formatToAdd(format: RuleFileFormat) {
  return format.format && { ...format.format, name: (format.state === 'clash' && format.free_name) || format.format.name }
}

/** The request that stores what was chosen. A profile that is left out leaves the formats only it scores out too. */
export function importBody(reading: RuleFileReading, choices: Choices): Required<RuleImportInput> {
  const byRef = new Map(reading.formats.map((f) => [f.ref, f]))
  const wanted = new Set<string>()
  const profiles = reading.profiles.flatMap((draft, i) => {
    const choice = choices.profiles[i]
    if (!draft.profile || !choice?.add) return []
    const scores = (draft.profile.scores ?? []).flatMap((score) => {
      const format = byRef.get(score.format)
      if (!format) return [score]
      const pick = choices.formats[format.ref]
      if (pick === 'add') {
        wanted.add(format.ref)
        return [score]
      }
      return pick === 'here' && format.existing_id ? [{ ...score, format: format.existing_id }] : []
    })
    return [{ ...draft.profile, name: choice.name.trim(), scores, ...(draft.guide_id ? { guide_id: draft.guide_id } : {}) }]
  })
  const formats = reading.formats.flatMap((f) => {
    const format = formatToAdd(f)
    const add = choices.formats[f.ref] === 'add' && (reading.kind !== 'quality-profiles' || wanted.has(f.ref))
    return format && add ? [{ ref: f.ref, format, ...(f.guide_id ? { guide_id: f.guide_id } : {}) }] : []
  })
  const qualities = reading.qualities.filter((q) => q.changed).map((q) => ({
    quality: q.quality,
    ...(q.limits ? { limits: q.limits } : {}),
    ...(q.title === null ? {} : { title: q.title }),
  }))
  return { formats, profiles, qualities }
}

/** The one format a file of custom formats holds, when it can be added. It goes to the editor, where it is saved. */
export function singleFormat(reading: RuleFileReading): RuleFileFormat | undefined {
  const [format] = reading.formats
  return reading.kind === 'custom-formats' && reading.formats.length === 1 && format?.format && format.state !== 'same' ? format : undefined
}

/** Nothing to say about a format: it is new, whole and means the same. */
export const isPlain = (format: RuleFileFormat) => format.state === 'new' && !format.needs_choice && format.notes.length === 0

/** The values of a quality that the file changes, as they are here and as they will be. */
export function qualityChanges(q: RuleFileQuality): { label: string; from: string; to: string }[] {
  const out: { label: string; from: string; to: string }[] = []
  if (q.title !== null && q.title !== q.current_title) out.push({ label: 'Title', from: q.current_title, to: q.title })
  const limits = q.limits
  if (limits) {
    const bound = (key: keyof SizeLimits, label: string, none: string) => {
      if (limits[key] === q.current_limits[key]) return
      out.push({ label, from: limitText(q.current_limits[key]) || none, to: limitText(limits[key]) || none })
    }
    bound('min', 'Minimum', '0')
    bound('preferred', 'Preferred', 'Unlimited')
    bound('max', 'Maximum', 'Unlimited')
  }
  return out
}

/** The button that stores the choices: "Add 2 custom formats". */
export function saveLabel(body: Required<RuleImportInput>): string {
  if (body.qualities.length > 0) return 'Save'
  if (body.profiles.length > 0) return titleCase(`Add ${plural(body.profiles.length, 'quality-profiles')}`)
  return titleCase(`Add ${plural(body.formats.length, 'custom-formats')}`)
}

/** What was stored, for the toast. */
export function storedText(stored: { formats: number; profiles: number; qualities: number }): string {
  if (stored.qualities > 0) return `Changed ${plural(stored.qualities, 'quality-definitions')}.`
  const parts = [
    stored.profiles > 0 && plural(stored.profiles, 'quality-profiles'),
    stored.formats > 0 && plural(stored.formats, 'custom-formats'),
  ].filter(Boolean)
  return `Added ${parts.join(' and ')}.`
}

/** The text for a refusal of a reading or an import. moss writes the sentences about a file. */
export function refusalText(error: unknown): string {
  if (error instanceof ApiError) {
    const name = (error.details as { name?: string | null } | undefined)?.name
    switch (error.code) {
      case 'body_too_large': return 'This file is too large. Import it in smaller parts.'
      case 'format_name_taken': return `There is a custom format with the name ${name ?? 'of one in this file'} now. Read the file again.`
      case 'profile_name_taken': return `Another profile has the name ${name ?? 'you chose'}. Choose another name.`
      case 'invalid_rule_file': return error.message
      case 'invalid_format':
      case 'invalid_profile': return name ? `${name}: ${error.message}` : error.message
    }
  }
  return describeError(error, '').message
}

/** The name of the file an export is saved as: "HD.json". */
export const fileName = (name: string) => `${name.trim().replace(/[^\p{L}\p{N}.-]+/gu, '_').replace(/^[_.]+|_+$/g, '') || 'kownip'}.json`
