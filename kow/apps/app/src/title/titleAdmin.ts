// What the title editing dialogs (Manage files, History, Edit, Delete) share: the tag rule, the text for the refusals that
// moss sends to them, and how a size and an episode read.
import { ApiError, describeError } from '@kow/shared'

/* ---- tags: moss's rule, so a bad tag is refused before Save ---- */

export const MAX_TAGS = 50
export const normalizeTag = (raw: string) => raw.trim().toLowerCase()
/** Why moss would refuse the tag (after `normalizeTag`), or null when it is valid. */
export function tagProblem(tag: string): string | null {
  if (tag.length === 0) return 'Error: a tag cannot be empty.'
  if (tag.length > 40) return 'Error: a tag can have at most 40 characters.'
  if (!/^[a-z0-9-]+$/.test(tag)) return 'Error: use only the letters a to z, the digits 0 to 9 and "-".'
  return null
}

/* ---- refusals ---- */

/** The field a 400 names (`details.field`), if any. */
export function refusedField(err: unknown): string | undefined {
  if (!(err instanceof ApiError) || !err.details || typeof err.details !== 'object') return undefined
  const field = (err.details as { field?: unknown }).field
  return typeof field === 'string' ? field : undefined
}

const CODE_TEXT: Record<string, string> = {
  files_not_writable: 'kownip cannot write to the library folder. Nothing changed on disk.',
  library_busy: 'The library is busy with a scan, a metadata refresh or a move. Try again when it is done.',
  history_not_failable: 'This entry cannot be marked failed. Only a grab or an import of a download that has not failed can.',
}

/** The text for a refusal, for the dialog that sent the request. */
export function refusalText(err: unknown, fallback: string): string {
  if (err instanceof ApiError) {
    if (err.code === 'folder_taken') {
      const path = (err.details as { path?: unknown } | undefined)?.path
      return `The folder ${typeof path === 'string' ? `"${path}" ` : ''}holds other files. Choose another folder.`
    }
    if (CODE_TEXT[err.code]) return CODE_TEXT[err.code]!
  }
  return describeError(err, fallback).message
}

/** The files a `files_not_deleted` refusal lists, as "path: reason". Empty for any other error. */
export function filesNotDeleted(err: unknown): string[] {
  if (!(err instanceof ApiError) || err.code !== 'files_not_deleted') return []
  const failed = (err.details as { failed?: unknown } | undefined)?.failed
  if (!Array.isArray(failed)) return []
  return failed.map((f: { path?: unknown; reason?: unknown }) => `${String(f.path ?? '')}: ${String(f.reason ?? '')}`)
}

/** "S01E02", or "Special 2" for season 0. */
export const episodeCode = (season: number, number: number) =>
  season === 0 ? `Special ${number}` : `S${String(season).padStart(2, '0')}E${String(number).padStart(2, '0')}`
