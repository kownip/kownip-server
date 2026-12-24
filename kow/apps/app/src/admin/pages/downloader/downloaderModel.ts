/* What a downloader's page says about its live state: the words, the sums and the order. No React here. */
import { duration } from '../acquisition/queueModel'
import type { StatusTone } from '../acquisition/queueModel'
import { MIN_SPEED_LIMIT, type TorrentJob, type UsenetAccountState, type UsenetJob, type UsenetSnapshot, type UsenetStream } from '../../api/queries/downloader'
import { TURN_WAIT_STEPS, WORK_STEPS } from '../../../title/acquisition'
import type { DownloadClient } from '../../api/queries/downloadClients'
import { clock } from '../../dates'
import { MB, formatBytes } from '../../../bytes'

/** `10 MB`, not `10.0 MB`. */
const plain = (text: string) => text.replace(/\.0 /, ' ')

/** `12.4 MB/s`, `0 B/s`. */
export const rate = (n: number) => `${plain(formatBytes(n))}/s`

/** The pause menu: the minutes each entry pauses for. */
export const PAUSE_CHOICES: { minutes: number; label: string }[] = [
  { minutes: 5, label: '5 min' },
  { minutes: 15, label: '15 min' },
  { minutes: 30, label: '30 min' },
  { minutes: 60, label: '1 h' },
  { minutes: 180, label: '3 h' },
]

/** The longest pause the API takes (24 h). */
export const MAX_PAUSE_MINUTES = 1440

/** The speed limit menu, in MB/s. */
export const LIMIT_CHOICES_MB = [1, 5, 10, 25, 50]

/** The smallest limit a field takes, in MB/s. A limit below the API's minimum (100 KB/s) is sent as that minimum. */
export const MIN_LIMIT_MB = 0.1

/** The most a field takes, in MB/s: more than any connection gives. */
export const MAX_LIMIT_MB = 100_000

/** A limit typed in MB/s as the bytes per second the API takes. */
export const limitBytes = (mb: number) => Math.max(MIN_SPEED_LIMIT, Math.round(mb * MB))

/** What the limit button says. */
export const limitLabel = (limit: number | null) => (limit == null ? 'No limit' : `Limit ${rate(limit)}`)

/** `Paused · resumes 14:05`, or `Paused` when only a person resumes it. */
export const pausedText = (u: Pick<UsenetSnapshot, 'resume_at'>) => (u.resume_at ? `Paused · resumes ${clock(u.resume_at)}` : 'Paused')

/** A job the engine still works on. */
export const isActive = (job: Pick<UsenetJob, 'state'>) => job.state === 'waiting' || job.state === 'checking' || job.state === 'downloading'

/** Nothing runs: not paused, no job open, no bytes moving. */
export const isIdle = (u: Pick<UsenetSnapshot, 'paused' | 'rate_bytes_per_second' | 'jobs'>) => !u.paused && u.rate_bytes_per_second === 0 && !u.jobs.some(isActive)

/** `4.6 GB · 12 min` for the cell that is captioned Left, or null when nothing is left. */
export function leftText(u: Pick<UsenetSnapshot, 'remaining_bytes' | 'eta_seconds'>): string | null {
  if (u.remaining_bytes <= 0) return null
  return [plain(formatBytes(u.remaining_bytes)), u.eta_seconds != null ? duration(u.eta_seconds) : ''].filter(Boolean).join(' · ')
}

/** The working folder cannot hold what is left to download. */
export const lowOnSpace = (u: Pick<UsenetSnapshot, 'free_bytes' | 'remaining_bytes'>) => u.free_bytes != null && u.free_bytes < u.remaining_bytes

// --- the speed -----------------------------------------------------------------

/** How many seconds one point of the speed chart covers. */
const POINT_SECONDS = 5

/** `4:30`. */
const minutesSeconds = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`

/** The second-by-second history (oldest first) as points of 5 seconds, each the mean of its seconds, named by how long
    ago it ended. */
export function speedPoints(history: readonly number[]): { ago: number; label: string; long: string; rate: number }[] {
  const points = []
  for (let end = history.length; end > 0; end -= POINT_SECONDS) {
    const seconds = history.slice(Math.max(0, end - POINT_SECONDS), end)
    const ago = history.length - end
    const label = ago === 0 ? 'Now' : `-${minutesSeconds(ago)}`
    points.push({ ago, label, long: ago === 0 ? 'Now' : `${minutesSeconds(ago)} ago`, rate: seconds.reduce((sum, n) => sum + n, 0) / seconds.length })
  }
  return points.reverse()
}

// --- the queue -----------------------------------------------------------------

/** The percent of a job's bytes that are on disk, or null while its size is not known. */
export function jobPercent(job: Pick<UsenetJob, 'state' | 'total_bytes' | 'remaining_bytes'>): number | null {
  if (job.state === 'completed') return 100
  if (!job.total_bytes) return null
  const done = job.total_bytes - (job.remaining_bytes ?? job.total_bytes)
  return Math.min(100, Math.max(0, Math.floor((done / job.total_bytes) * 100)))
}

/** The step of a check as a person reads it: `Par2` is PAR2, and the step that is only called Checking adds nothing. */
const stepLabel = (step: string | null) => (!step || step.toLowerCase() === 'checking' ? '' : step.toLowerCase() === 'par2' ? 'PAR2' : step)

/** The word of a job's state and its tone. A check names the step it is on (`Checking · PAR2`), and a job that waits says so. */
export function jobWord(job: Pick<UsenetJob, 'state' | 'step'>): { word: string; tone: StatusTone } {
  switch (job.state) {
    case 'waiting': return job.step && TURN_WAIT_STEPS[job.step] ? { word: job.step, tone: 'muted' } : { word: 'Waiting', tone: 'warning' }
    case 'checking':
      if (job.step && WORK_STEPS[job.step]) return { word: job.step, tone: 'muted' }
      return { word: ['Checking', stepLabel(job.step)].filter(Boolean).join(' · '), tone: 'muted' }
    case 'downloading': return { word: 'Downloading', tone: 'positive' }
    case 'completed': return { word: 'Done', tone: 'muted' }
    case 'failed': return { word: 'Failed', tone: 'negative' }
  }
}

/** The percent shown beside the word: the step's while a job is checked, else the bytes'. */
export const jobStatePercent = (job: UsenetJob): number | null => (job.state === 'checking' ? job.step_percent : null)

/** Seconds left of an open job, null when it has no estimate or is not working. */
export const jobEta = (job: UsenetJob): number | null => (job.state === 'downloading' ? job.eta_seconds : null)

/** The jobs in table order: the open ones first, then the finished, each group in the order the API gave. */
export function orderedJobs(jobs: UsenetJob[]): UsenetJob[] {
  return [...jobs.filter(isActive), ...jobs.filter((j) => !isActive(j))]
}

// --- the streams ---------------------------------------------------------------

/** The streamed files in table order: those reading now first, then the others, each newest first (the API gives them
    oldest first, one entry per file). `key` is the file. */
export function orderedStreams(streams: readonly UsenetStream[]): (UsenetStream & { key: string })[] {
  const reading = (s: UsenetStream) => (s.rate_bytes_per_second > 0 ? 0 : 1)
  return streams.map((s) => ({ ...s, key: s.file_id })).reverse().sort((a, b) => reading(a) - reading(b))
}

/** Seconds a stream has been open, never below 0 (the server's clock may run ahead of this one). */
export const openSeconds = (s: Pick<UsenetStream, 'opened_at'>, now: Date) => Math.max(0, (now.getTime() - Date.parse(s.opened_at)) / 1000)

// --- the accounts --------------------------------------------------------------

/** The state of an account as a word and a pill tone. */
export const ACCOUNT_STATE: Record<UsenetAccountState['state'], { word: string; tone: 'positive' | 'neutral' | 'warning' | 'negative' | 'running' }> = {
  connected: { word: 'Connected', tone: 'positive' },
  connecting: { word: 'Connecting', tone: 'running' },
  idle: { word: 'Idle', tone: 'neutral' },
  error: { word: "Can't connect", tone: 'negative' },
  disabled: { word: 'Off', tone: 'neutral' },
}

/** `12 of 25 in use`. */
export const connectionsText = (c: UsenetAccountState['connections']) => `${c.busy} of ${c.limit} in use`

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** The names as a sentence: `A`, `A and B`, `A, B and C`. */
export const listText = (names: string[]) => (names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`)

interface Ranked { id?: string; name: string; priority: number }

/** The accounts in the order kownip asks them, each with its role: the lowest priority number is the Primary, each
    higher number the next fallback. Accounts with the same number share the load (`shares`: the names of the others). */
export function accountRoles<A extends Ranked>(accounts: readonly A[]): { account: A; role: string; shares: string[] }[] {
  const sorted = accounts.toSorted((a, b) => a.priority - b.priority)
  const levels = [...new Set(sorted.map((a) => a.priority))]
  return sorted.map((account) => {
    const level = levels.indexOf(account.priority)
    return {
      account,
      role: level === 0 ? 'Primary' : `Fallback ${level}`,
      shares: sorted.filter((other) => other !== account && other.priority === account.priority).map((other) => other.name),
    }
  })
}

/** `Shares load with A and B`, or null for an account alone at its priority. */
export const sharesText = (shares: string[]) => (shares.length > 0 ? `Shares load with ${listText(shares)}` : null)

/** The provider counts every connection of one account (a host and a user name), whoever opens it. For an account of
    downloader `self`, the other enabled downloaders that sign in to the same account with an enabled account of their
    own, and how many connections each opens. */
export function sameAccountElsewhere(
  account: { host: string; username: string },
  self: string,
  clients: readonly DownloadClient[],
): { name: string; connections: number }[] {
  const host = account.host.trim().toLowerCase()
  const user = account.username.trim()
  if (!host) return []
  return clients
    .filter((c) => c.id !== self && c.kind === 'usenet' && c.enabled)
    .map((c) => ({
      name: c.name,
      connections: (c.accounts ?? [])
        .filter((a) => a.enabled && a.host.trim().toLowerCase() === host && a.username.trim() === user)
        .reduce((sum, a) => sum + a.connections, 0),
    }))
    .filter((use) => use.connections > 0)
}

/** The hint under an account that another downloader also uses, or null. */
export function sharedAccountHint(uses: { name: string; connections: number }[]): string | null {
  if (uses.length === 0) return null
  const parts = uses.map((use) => `${use.name} with ${plural(use.connections, 'connection')}`)
  return `Also used by ${listText(parts)}. Your provider's plan must cover ${uses.length === 1 ? 'both' : 'all of them'}.`
}

/** `1,204,311`. */
export const count = (n: number) => n.toLocaleString('en-GB')

// --- the torrents ----------------------------------------------------------------

/** `12 torrents · 2 downloading · 9 seeding`: the states that hold none are left out. */
export function torrentsText(torrents: readonly Pick<TorrentJob, 'state'>[]): string {
  const by = (state: TorrentJob['state']) => torrents.filter((t) => t.state === state).length
  const part = (n: number, word: string) => (n > 0 ? `${count(n)} ${word}` : '')
  return [`${count(torrents.length)} ${torrents.length === 1 ? 'torrent' : 'torrents'}`, part(by('downloading'), 'downloading'), part(by('seeding'), 'seeding')].filter(Boolean).join(' · ')
}

export function torrentWord(state: TorrentJob['state']): { word: string; tone: StatusTone } {
  switch (state) {
    case 'checking': return { word: 'Checking', tone: 'muted' }
    case 'downloading': return { word: 'Downloading', tone: 'positive' }
    case 'seeding': return { word: 'Seeding', tone: 'muted' }
    case 'paused': return { word: 'Paused', tone: 'warning' }
    case 'completed': return { word: 'Done', tone: 'muted' }
    case 'failed': return { word: 'Failed', tone: 'negative' }
  }
}

/** `1.50`; empty while no ratio is known. */
export const ratioText = (ratio: number | null) => (ratio == null ? '' : ratio.toFixed(2))
