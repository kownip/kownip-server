/* Pure logic for the file naming settings and the rename preview: the form state, the labels Sonarr and Radarr
   use, and moss's refusals mapped to fields. */
import { ApiError, describeError } from '@kow/shared'
import type { NamingConfig, NamingSettings, NamingTest, RenameItem, RenamePreview } from '../api/queries/naming'

export type ColonKind = 'delete' | 'dash' | 'space_dash' | 'space_dash_space' | 'smart' | 'custom'
export type MultiEpisode = NonNullable<NamingConfig['multi_episode']>

/** The text fields of the settings. */
export type FormatField =
  | 'movie_file' | 'movie_folder' | 'standard_episode' | 'daily_episode' | 'anime_episode'
  | 'series_folder' | 'season_folder' | 'specials_folder' | 'movie_default_group' | 'episode_default_group'

export interface NamingDraft {
  replaceIllegal: boolean
  colon: ColonKind
  /** The text for `colon: custom`. */
  colonCustom: string
  multiEpisode: MultiEpisode
  formats: Record<FormatField, string>
}

/** The token list a field accepts (`NamingSettings.tokens`). */
export type TokenKind = keyof NamingSettings['tokens']

export interface FieldInfo {
  field: FormatField
  label: string
  hint?: string
  /** The tokens offered for the field; none for a plain text field. */
  tokens?: TokenKind
  /** The sample name moss makes from this field. */
  sample?: keyof NamingTest
}

export const COLON_CHOICES: { value: ColonKind; label: string }[] = [
  { value: 'delete', label: 'Delete' },
  { value: 'dash', label: 'Replace With Dash' },
  { value: 'space_dash', label: 'Replace With Space Dash' },
  { value: 'space_dash_space', label: 'Replace With Space Dash Space' },
  { value: 'smart', label: 'Smart Replace' },
  { value: 'custom', label: 'Custom' },
]

export const MULTI_EPISODE_CHOICES: { value: MultiEpisode; label: string; example: string }[] = [
  { value: 'extend', label: 'Extend', example: 'S01E01-02-03' },
  { value: 'duplicate', label: 'Duplicate', example: 'S01E01.S01E02' },
  { value: 'repeat', label: 'Repeat', example: 'S01E01E02E03' },
  { value: 'scene', label: 'Scene', example: 'S01E01-E02-E03' },
  { value: 'range', label: 'Range', example: 'S01E01-03' },
  { value: 'prefixed_range', label: 'Prefixed Range', example: 'S01E01-E03' },
]

export const MOVIE_FIELDS: FieldInfo[] = [
  { field: 'movie_file', label: 'Standard Movie Format', tokens: 'movie_file', sample: 'movie_file' },
  { field: 'movie_folder', label: 'Movie Folder Format', tokens: 'movie_folder', sample: 'movie_folder' },
]

export const EPISODE_FIELDS: FieldInfo[] = [
  { field: 'standard_episode', label: 'Standard Episode Format', tokens: 'episode_file', sample: 'episode_file' },
  { field: 'daily_episode', label: 'Daily Episode Format', tokens: 'episode_file', hint: 'Kept for an import from Sonarr. kownip has no daily series type yet, so every show uses the standard format.' },
  { field: 'anime_episode', label: 'Anime Episode Format', tokens: 'episode_file', hint: 'Kept for an import from Sonarr. kownip has no anime series type yet, so every show uses the standard format.' },
  { field: 'series_folder', label: 'Series Folder Format', tokens: 'series_folder', sample: 'series_folder' },
  { field: 'season_folder', label: 'Season Folder Format', tokens: 'season_folder', sample: 'season_folder' },
  { field: 'specials_folder', label: 'Specials Folder Format', tokens: 'season_folder' },
]

export const GROUP_FIELDS: FieldInfo[] = [
  { field: 'movie_default_group', label: 'Movie Release Group', hint: 'What {Release Group} shows in a movie name when the file has no group.' },
  { field: 'episode_default_group', label: 'Episode Release Group', hint: 'What {Release Group} shows in an episode name when the file has no group.' },
]

export const ALL_FIELDS: FieldInfo[] = [...MOVIE_FIELDS, ...EPISODE_FIELDS, ...GROUP_FIELDS]

const FIELD_NAMES = ALL_FIELDS.map((f) => f.field)

/** The form state of saved settings. A field moss leaves out is empty. */
export function fromSettings(s: NamingConfig): NamingDraft {
  const formats = Object.fromEntries(FIELD_NAMES.map((f) => [f, s[f] ?? ''])) as Record<FormatField, string>
  const colon = s.colon
  return {
    replaceIllegal: s.replace_illegal ?? true,
    colon: typeof colon === 'object' && colon ? 'custom' : (colon ?? 'smart'),
    colonCustom: typeof colon === 'object' && colon ? colon.custom : '',
    multiEpisode: s.multi_episode ?? 'prefixed_range',
    formats,
  }
}

export function toConfig(d: NamingDraft): NamingConfig {
  return {
    replace_illegal: d.replaceIllegal,
    colon: d.colon === 'custom' ? { custom: d.colonCustom } : d.colon,
    multi_episode: d.multiEpisode,
    ...d.formats,
  }
}

export const sameDraft = (a: NamingDraft, b: NamingDraft) => JSON.stringify(toConfig(a)) === JSON.stringify(toConfig(b))

/** A refusal: one message per field, plus a message for the whole form. */
export interface NamingProblems {
  fields: Partial<Record<FormatField | 'colon' | 'multi_episode', string>>
  form?: string
}

/** moss's `invalid_naming` lists each `field` and the message Sonarr or Radarr would give. */
export function problemsFrom(error: unknown): NamingProblems {
  if (error instanceof ApiError && error.code === 'invalid_naming') {
    const list = (error.details as { violations?: { field?: string; message?: string }[] } | undefined)?.violations ?? []
    const fields: NamingProblems['fields'] = {}
    const loose: string[] = []
    for (const v of list) {
      const message = v.message ?? error.message
      const known = v.field && (FIELD_NAMES as string[]).concat('colon', 'multi_episode').includes(v.field)
      if (known) {
        const key = v.field as keyof NamingProblems['fields']
        fields[key] = fields[key] ? `${fields[key]} ${message}` : message
      } else loose.push(message)
    }
    return { fields, form: loose.length > 0 || list.length === 0 ? (loose.join(' ') || error.message) : undefined }
  }
  return { fields: {}, form: describeError(error, "Couldn't save the naming settings").message }
}

/** Put `{token}` into `text` at the selection, replacing what is selected. Returns the text and the caret after it. */
export function insertToken(text: string, token: string, start = text.length, end = start): { text: string; caret: number } {
  const piece = `{${token}}`
  const before = text.slice(0, start)
  const after = text.slice(end)
  const gap = before && !/[\s([{.\-_]$/.test(before) ? ' ' : ''
  return { text: before + gap + piece + after, caret: before.length + gap.length + piece.length }
}

/* The rename preview. */

export type RenameStatus = RenameItem['status']

export const STATUS_LABEL: Record<RenameStatus, string> = {
  move: 'Rename',
  unchanged: 'No Change',
  collision: 'Name Taken',
  too_long: 'Too Long',
  missing_metadata: 'No Name',
  unsafe: 'Unsafe Path',
}

export const STATUS_TIP: Record<RenameStatus, string> = {
  move: 'This file gets the new name.',
  unchanged: 'The file already has this name.',
  collision: 'Another file has the new name, on disk or in this rename. The file keeps its name.',
  too_long: 'The new path is longer than the file system allows. The file keeps its name.',
  missing_metadata: 'kownip has too little information to make a name. The file keeps its name.',
  unsafe: 'The new path would go outside the library. The file keeps its name.',
}

/** Moves first, then the problems, each A to Z by the current path. */
export function sortItems(items: RenameItem[]): RenameItem[] {
  const rank = (s: RenameStatus) => (s === 'move' ? 0 : 1)
  return [...items].sort((a, b) => rank(a.status) - rank(b.status) || a.from.localeCompare(b.from))
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** One line about a preview: "3 files to rename, 1 kept (name taken)". */
export function previewSummary(p: RenamePreview): string {
  const { move, collision, too_long, missing_metadata, unsafe } = p.counts
  const kept = collision + too_long + missing_metadata + unsafe
  if (move === 0 && kept === 0) return 'Every file already has the right name.'
  const parts = [move > 0 ? `${plural(move, 'file')} to rename` : 'No file to rename']
  if (kept > 0) {
    const why = (
      [[collision, 'name taken'], [too_long, 'too long'], [missing_metadata, 'no name'], [unsafe, 'unsafe path']] as [number, string][]
    ).filter(([n]) => n > 0).map(([n, w]) => `${n} ${w}`)
    parts.push(`${kept} kept (${why.join(', ')})`)
  }
  return parts.join(', ')
}

/** Split a path into its folder (with the last `/`) and its file name, to show the name in full and the folder faint. */
export function splitPath(path: string): { folder: string; name: string } {
  const i = path.lastIndexOf('/')
  return i < 0 ? { folder: '', name: path } : { folder: path.slice(0, i + 1), name: path.slice(i + 1) }
}
