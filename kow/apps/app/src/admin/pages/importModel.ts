import type { AddedLibraries, LibraryImport, LibraryImportCandidate, NewLibrarySetUp } from '../api/queries/libraries'

export type Kind = 'movies' | 'shows'

/** What the admin changed on one row; anything left out falls back to what moss suggested. */
export interface RowEdit {
  selected?: boolean
  name?: string
  kind?: Kind
}

/** Options that apply to the whole batch. */
export interface ImportOptions {
  /** Use the kind moss guessed. Off, every row takes `defaultKind`. */
  detect: boolean
  /** The kind for rows moss could not guess, or for all rows when `detect` is off. */
  defaultKind: Kind
  prefix: string
  suffix: string
}

export const DEFAULT_OPTIONS: ImportOptions = { detect: true, defaultKind: 'movies', prefix: '', suffix: '' }

export interface Row {
  candidate: LibraryImportCandidate
  selected: boolean
  /** The name as typed or suggested, before the prefix and suffix. */
  name: string
  kind: Kind
}

export function rowFor(candidate: LibraryImportCandidate, edit: RowEdit | undefined, options: ImportOptions): Row {
  const guessed = options.detect ? candidate.kind : null
  return {
    candidate,
    // A folder that is already a library cannot be added again.
    selected: !candidate.existing_library && (edit?.selected ?? candidate.recommended),
    name: edit?.name ?? candidate.name,
    kind: edit?.kind ?? guessed ?? options.defaultKind,
  }
}

export const finalName = (row: Row, options: ImportOptions) =>
  `${options.prefix}${row.name.trim()}${options.suffix}`.trim()

/** The request for the selected rows. A row with an empty name is left to moss to refuse, so the admin sees why. */
export function importRequest(rows: Row[], options: ImportOptions, scanSchedule: string): LibraryImport & { scan_schedule: string } {
  return {
    scan_schedule: scanSchedule,
    items: rows
      .filter((r) => r.selected)
      .map((r) => ({ name: finalName(r, options), kind: r.kind, root_path: r.candidate.root_path })),
  }
}

/** One short sentence on what moss found in a folder, for its row. The detector's own wording is the tooltip. */
export function foundText(candidate: LibraryImportCandidate): string {
  if (!candidate.kind) {
    const note = candidate.note?.trim() || 'no video files found'
    return `${note[0]!.toUpperCase()}${note.slice(1)}${/[.!?]$/.test(note) ? '' : '.'}`
  }
  const type = candidate.kind === 'shows' ? 'Series' : 'Movies'
  if (candidate.confidence === 'high') return `Folder matches ${type} structure.`
  if (candidate.confidence === 'medium') return `Probably ${type} structure.`
  return 'Mixed structure, so check the type.'
}

/** The toast when libraries were added: what was added and whether it is being scanned. */
export function addedText({ setUp }: AddedLibraries, severalAsked: boolean): string {
  const scans = setUp.filter((s) => s.scanning).length
  if (!severalAsked && setUp[0]) return `Added ${setUp[0].library.name}.${scans ? ' Scan started.' : ''}`
  const scanned = scans === 0 ? '' : scans === setUp.length ? ' Scans started.' : ` ${scans} of them ${scans === 1 ? 'is' : 'are'} being scanned.`
  return `Added ${setUp.length} ${setUp.length === 1 ? 'library' : 'libraries'}.${scanned}`
}

const PROBLEM: Record<NewLibrarySetUp['failed'][number], string> = {
  metadata: 'Kownip could not turn off the metadata lookup. Turn it off in Edit library, under Metadata.',
  segments: 'Kownip could not turn off the detection of intros and outros. Turn it off in the Library settings, under Segments.',
  schedule: 'Kownip could not set the scan schedule, so it is “Manual only”. Set it in Edit library, under General.',
  scan: 'Kownip could not start the scan. Start it from the menu of the library.',
}

/** What did not work, a line for each folder: why it did not become a library, or what to change in the new library. */
export function problemsOf({ results, setUp }: AddedLibraries): { path: string; name: string; text: string }[] {
  const refused = results.filter((r) => r.status !== 'created').map((r) => ({
    path: r.root_path,
    name: r.name,
    text: r.status === 'exists' ? 'Another library already uses this folder.' : r.error?.message ?? 'Kownip could not add this folder.',
  }))
  const unfinished = setUp.filter((s) => s.failed.length > 0).map(({ library, failed }) => {
    const notScanned = failed.includes('metadata') || failed.includes('segments')
      ? ['The library was added but not scanned, and its schedule is “Manual only”. After the change, set the schedule and start a scan.']
      : []
    return { path: library.root_path, name: library.name, text: [...failed.map((f) => PROBLEM[f]), ...notScanned].join(' ') }
  })
  return [...refused, ...unfinished]
}
