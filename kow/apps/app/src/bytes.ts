/* The one unit rule for sizes and speeds: 1 KB is 1024 bytes, as moss counts every size a person types (a cache, a
   release limit, a custom format). So a size reads the same in its setting and on every page. */

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']

export const MB = 1024 ** 2
export const GB = 1024 ** 3

/** One decimal below 100, none from there on. The number is rounded before the unit is picked: 1024.0 MB is 1.0 GB. */
const digits = (value: number, unit: number) => (unit === 0 || value >= 99.95 ? String(Math.round(value)) : value.toFixed(1))

function unitOf(bytes: number): number {
  let unit = 0
  for (let value = bytes; value >= 1023.5 && unit < UNITS.length - 1; value /= 1024) unit++
  return unit
}

/** "812 B", "4.3 GB", "590 MB". */
export function formatBytes(bytes: number): string {
  const n = Math.max(0, bytes)
  const unit = unitOf(n)
  return `${digits(n / 1024 ** unit, unit)} ${UNITS[unit]}`
}

/** "1.4 of 2.2 GB": the part done, in the unit of the whole. */
export function formatBytesOf(done: number, total: number): string {
  const unit = unitOf(total)
  const whole = unit === 0 || total / 1024 ** unit >= 99.95
  const show = (n: number) => (n / 1024 ** unit).toFixed(whole ? 0 : 1)
  return `${show(done)} of ${show(total)} ${UNITS[unit]}`
}
