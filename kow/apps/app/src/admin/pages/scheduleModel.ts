import { timeOfDay } from '../dates'

/** Ready-made schedules the input offers. `value` is what moss stores. */
export interface SchedulePreset { value: string; label: string }

export const SCHEDULE_PRESETS: SchedulePreset[] = [
  { value: '1h', label: 'Every hour' },
  { value: '6h', label: 'Every 6 hours' },
  { value: '12h', label: 'Every 12 hours' },
  { value: '@daily', label: 'Every day at midnight' },
  { value: '0 3 * * *', label: `Every day at ${timeOfDay(3)}` },
  { value: '0 3 * * 0', label: `Every Sunday at ${timeOfDay(3)}` },
]

export const MANUAL_PRESET: SchedulePreset = { value: 'manual', label: 'Manual only' }
export const CUSTOM = 'custom'

/** moss writes whole hours as "6h0m0s"; the presets say "6h". Same schedule, shorter text. */
function shortText(text: string): string {
  const t = text.trim()
  const hours = /^(\d+)h(?:0m)?(?:0s)?$/.exec(t)
  return hours ? `${hours[1]}h` : t
}

/** The preset that `text` equals, or CUSTOM when none does. */
export function presetFor(text: string, allowManual: boolean): string {
  const t = shortText(text)
  if (allowManual && t === MANUAL_PRESET.value) return t
  return SCHEDULE_PRESETS.find((p) => p.value === t)?.value ?? CUSTOM
}

const plural = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'}`

/** The seconds of a duration as moss writes it ("24h0m0s", "1h30m0s", "5m0s") or as typed ("6h", "90m"); null when the
    text is not one. */
export function durationSeconds(text: string): number | null {
  const m = /^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$/.exec(text.trim())
  if (!m || !(m[1] || m[2] || m[3])) return null
  return Number(m[1] ?? 0) * 3600 + Number(m[2] ?? 0) * 60 + Number(m[3] ?? 0)
}

/** An interval in words, in its largest whole unit: "Every day", "Every 6 hours", "Every 90 minutes". */
export function describeInterval(seconds: number): string {
  if (seconds % 86_400 === 0) return seconds === 86_400 ? 'Every day' : `Every ${plural(seconds / 86_400, 'day')}`
  if (seconds % 3600 === 0) return seconds === 3600 ? 'Every hour' : `Every ${plural(seconds / 3600, 'hour')}`
  if (seconds % 60 === 0) return seconds === 60 ? 'Every minute' : `Every ${plural(seconds / 60, 'minute')}`
  return `Every ${plural(seconds, 'second')}`
}

const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']

/** The cron texts people pick most, in words; null for any other. */
function describeCron(text: string): string | null {
  const daily = /^(\d{1,2}) (\d{1,2}) \* \* \*$/.exec(text)
  if (daily) return daily[1] === '0' && daily[2] === '0' ? 'Every day at midnight' : `Every day at ${timeOfDay(Number(daily[2]), Number(daily[1]))}`
  const weekly = /^(\d{1,2}) (\d{1,2}) \* \* ([0-6])$/.exec(text)
  if (weekly) return `Every ${WEEKDAYS[Number(weekly[3])]} at ${timeOfDay(Number(weekly[2]), Number(weekly[1]))}`
  const hourly = /^(\d{1,2}) \* \* \* \*$/.exec(text)
  if (hourly) return hourly[1] === '0' ? 'Every hour' : `Every hour at :${hourly[1]!.padStart(2, '0')}`
  return null
}

/** A schedule in words, whatever form moss sends: "Every day" for "24h0m0s" and for "24h", "Every 6 hours", "Every day at
    3:00 AM" for "0 3 * * *", "Manual only". A cron text with no plain words is shown as stored. */
export function describeSchedule(text: string): string {
  const t = text.trim()
  if (t === MANUAL_PRESET.value || t === '') return MANUAL_PRESET.label
  const seconds = durationSeconds(t)
  if (seconds !== null && seconds > 0) return describeInterval(seconds)
  const cron = describeCron(t.replace(/\s+/g, ' '))
  if (cron) return cron
  return SCHEDULE_PRESETS.find((p) => p.value === t)?.label ?? t
}
