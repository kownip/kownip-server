import type { LogRow, LogStatus } from '../api/queries/logs'
import { momentSeconds } from '../dates'
import { formatBytes } from '../../bytes'

/** An age in seconds as text: "48 hours", "14 days". */
export function age(seconds: number): string {
  const hours = Math.round(seconds / 3600)
  if (hours < 48) return hours === 1 ? '1 hour' : `${hours} hours`
  return `${Math.round(hours / 24)} days`
}

const LEVEL_LABEL: Record<LogRow['level'], string> = { trace: 'Trace', debug: 'Debug', info: 'Info', warn: 'Warning', error: 'Error' }
export const levelLabel = (level: LogRow['level']) => LEVEL_LABEL[level]

/** The facts of the status panel, as name and value. */
export function statusLines(status: LogStatus): [string, string][] {
  if (!status.stored) return [['Stored log', 'Off. The server could not open logs.db.']]
  const lines: [string, string][] = [
    ['Disk use', `${formatBytes(status.used_bytes)} of ${formatBytes(status.max_bytes)}`],
    [
      'Kept for',
      `debug ${age(status.max_age_seconds.low)}, info ${age(status.max_age_seconds.normal)}, warnings and errors ${age(status.max_age_seconds.high)}`,
    ],
  ]
  if (status.last_purge) {
    const removed = status.last_purge.by_age + status.last_purge.by_size
    lines.push(['Last clean-up', `${momentSeconds(status.last_purge.at)}, ${removed} rows removed`])
  }
  if (status.dropped > 0) lines.push(['Not stored', `${status.dropped} rows since the server started, because too many came at once`])
  if (!status.file) lines.push(['Log file', 'Off. The server could not write its log folder.'])
  return lines
}
