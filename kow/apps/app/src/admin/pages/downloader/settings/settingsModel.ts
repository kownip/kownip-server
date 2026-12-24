/* What the settings forms of one downloader say: the values of each section as a form holds them, the part of the client
   a form sends, and what it refuses before it sends. No React here. */
import type { DownloadClientInput } from '../../../api/queries/downloadClients'
import { accountInputs, type Downloader } from '../../../api/queries/downloader'
import { MAX_LIMIT_MB, MIN_LIMIT_MB, limitBytes } from '../downloaderModel'
import { hasControls } from '../flavours'
import { MB } from '../../../../bytes'

export type Problems<F> = Partial<Record<keyof F, string>>
type Part = Partial<DownloadClientInput>

/** The field a refusal from the server names (`speed_limit_bytes_per_second`), so the form shows it under that field. */
export const fieldOf = (error: unknown): string | undefined => (error as { details?: { field?: string } } | undefined)?.details?.field

// --- general: the name, on or off, and the speed limit -----------------------------

export interface GeneralForm { name: string; enabled: boolean; limited: boolean; mb: string }

/** `2.5`, `0.1`: a limit in MB/s as text, two decimals at most. */
const mbText = (bytes: number) => String(Math.round((bytes / MB) * 100) / 100)

export const generalOf = (c: Downloader): GeneralForm => {
  const limit = c.speed_limit_bytes_per_second ?? null
  return { name: c.name, enabled: c.enabled, limited: limit != null, mb: limit != null ? mbText(limit) : '' }
}

export function generalProblems(form: GeneralForm): Problems<GeneralForm> {
  if (!form.name.trim()) return { name: 'Type a name.' }
  if (!form.limited) return {}
  const mb = Number(form.mb.replace(',', '.'))
  if (!form.mb.trim() || !Number.isFinite(mb)) return { mb: 'Type a speed in MB/s.' }
  if (mb < MIN_LIMIT_MB) return { mb: `Use ${MIN_LIMIT_MB} MB/s or more. For no limit, turn the limit off.` }
  if (mb > MAX_LIMIT_MB) return { mb: 'That is more than any connection gives.' }
  return {}
}

/** The general part. The speed limit goes only with a downloader in download mode: the API refuses it on demand. */
export const generalPart = (c: Downloader) => (form: GeneralForm): Part => ({
  name: form.name.trim(),
  enabled: form.enabled,
  ...(hasControls(c) ? { speed_limit_bytes_per_second: form.limited ? limitBytes(Number(form.mb.replace(',', '.'))) : null } : {}),
})

// --- downloads: the article check (Usenet) or the seeding (torrent) ------------------

export type Verify = NonNullable<Downloader['verify']>

/** One plain line for each choice of the article check. */
export const VERIFY_CHOICES: { value: Verify; label: string; hint: string }[] = [
  { value: 'header', label: 'Header', hint: 'Checks the first article of each file and goes on at once. The rest is read after.' },
  { value: 'full', label: 'Full', hint: 'Checks every article of every playable file first. Slower to start, safer.' },
]

export type ActiveJobs = NonNullable<Downloader['active_jobs']>

export const ACTIVE_JOBS_CHOICES: { value: ActiveJobs; label: string }[] = [
  { value: '1', label: '1' }, { value: '2', label: '2' }, { value: '3', label: '3' }, { value: '4', label: '4' }, { value: 'all', label: 'All' },
]

export interface SeedingForm { seedRatio: string; seedMinutes: string }

export const seedingOf = (c: Downloader): SeedingForm => ({
  seedRatio: c.seed_ratio != null ? String(c.seed_ratio) : '',
  seedMinutes: c.seed_minutes != null ? String(c.seed_minutes) : '',
})

export function seedingProblems(form: SeedingForm): Problems<SeedingForm> {
  const problems: Problems<SeedingForm> = {}
  if (form.seedRatio && !(Number(form.seedRatio) >= 0 && Number(form.seedRatio) <= 1000)) problems.seedRatio = 'Use 0 to 1000, or leave it empty.'
  if (form.seedMinutes && !(Number.isInteger(Number(form.seedMinutes)) && Number(form.seedMinutes) >= 0)) problems.seedMinutes = 'Use a whole number of minutes, or leave it empty.'
  return problems
}

/** An empty field seeds with no end: the field is left out. */
export const seedingPart = (form: SeedingForm): Part => ({
  ...(form.seedRatio ? { seed_ratio: Number(form.seedRatio) } : {}),
  ...(form.seedMinutes ? { seed_minutes: Number(form.seedMinutes) } : {}),
})

// --- streaming (Usenet on demand) -----------------------------------------------------

export type OnUnhealthy = NonNullable<Downloader['on_unhealthy']>

/** One plain line for each choice of what happens to a broken file. */
export const UNHEALTHY_CHOICES: { value: OnUnhealthy; label: string; hint: string }[] = [
  { value: 'research', label: 'Search again', hint: 'Blocks the release, deletes the file and searches for another release.' },
  { value: 'remove', label: 'Remove it', hint: 'Blocks the release and deletes the file. No new search.' },
  { value: 'nothing', label: 'Leave it', hint: 'Keeps the file and only writes a line to the history.' },
]

/** `idle` is the connections each account keeps open, by account id, as typed. */
export interface StreamingForm {
  verify: Verify
  repair: boolean
  on_unhealthy: OnUnhealthy
  idle: Record<string, string>
}

export function streamingOf(c: Downloader): StreamingForm {
  return {
    verify: c.verify ?? 'header',
    repair: (c.repair ?? 'on') === 'on',
    on_unhealthy: c.on_unhealthy ?? 'research',
    idle: Object.fromEntries((c.accounts ?? []).map((a) => [a.id, a.idle_connections != null ? String(a.idle_connections) : ''])),
  }
}

/** The most connections an account keeps open: no more than its connections. */
export function idleError(idle: string, connections: number): string | undefined {
  if (!idle) return undefined
  const n = Number(idle)
  if (Number.isInteger(n) && n >= 0 && n <= connections) return undefined
  return `Use 0 to ${connections}.`
}

/** A bad kept-open count, under `idle`, with the first account it is wrong for. */
export function streamingProblems(c: Downloader) {
  return (form: StreamingForm): Problems<StreamingForm> => {
    const bad = (c.accounts ?? []).map((a) => ({ a, error: idleError(form.idle[a.id] ?? '', a.connections) })).find((x) => x.error)
    return bad ? { idle: `${bad.a.name}: ${bad.error}` } : {}
  }
}

export const streamingPart = (c: Downloader) => (form: StreamingForm): Part => ({
  verify: form.verify,
  repair: form.repair ? 'on' : 'off',
  on_unhealthy: form.on_unhealthy,
  // An empty field leaves the count out: the server keeps 2, or fewer to fit.
  accounts: accountInputs(c).map((account) => {
    const idle = account.id ? form.idle[account.id] : undefined
    const kept = { ...account }
    delete kept.idle_connections
    return idle ? { ...kept, idle_connections: Number(idle) } : kept
  }),
})

// --- routing -----------------------------------------------------------------------

export type OnImportFailure = NonNullable<DownloadClientInput['on_import_failure']>

export interface RoutingForm {
  category: string
  priority: string
  tags: string[]
  removeCompleted: boolean
  removeFailed: boolean
  onImportFailure: OnImportFailure
  redownloadFailed: boolean
}

export const routingOf = (c: Downloader): RoutingForm => ({
  category: c.category,
  priority: String(c.priority),
  tags: c.tags,
  removeCompleted: c.remove_completed,
  removeFailed: c.remove_failed,
  onImportFailure: c.on_import_failure,
  redownloadFailed: c.redownload_failed,
})

export function routingProblems(form: RoutingForm): Problems<RoutingForm> {
  const n = Number(form.priority)
  return Number.isInteger(n) && n >= 1 && n <= 50 ? {} : { priority: 'Use a whole number from 1 to 50.' }
}

export const routingPart = (form: RoutingForm): Part => ({
  category: form.category.trim() || 'kownip',
  priority: Number(form.priority),
  tags: form.tags,
  remove_completed: form.removeCompleted,
  remove_failed: form.removeFailed,
  on_import_failure: form.onImportFailure,
  redownload_failed: form.redownloadFailed,
})

/** The routing fields by the name the API gives them, so a refusal lands on the field it is about. */
export const ROUTING_FIELDS: Record<string, keyof RoutingForm> = {
  remove_completed: 'removeCompleted', remove_failed: 'removeFailed', on_import_failure: 'onImportFailure', redownload_failed: 'redownloadFailed',
}
