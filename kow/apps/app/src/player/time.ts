/** Seconds as "14:22" or "1:04:09". */
export function stamp(s: number): string {
  if (!Number.isFinite(s) || s < 0) s = 0
  const t = Math.floor(s)
  const h = Math.floor(t / 3600)
  const m = Math.floor((t % 3600) / 60)
  const sec = String(t % 60).padStart(2, '0')
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`
}

/** A position moved by `by` seconds, kept inside the video. */
export function seekTo(at: number, by: number, duration: number): number {
  const end = Number.isFinite(duration) ? duration : Infinity
  return Math.min(Math.max(0, at + by), end)
}

/** How far along a bar a pointer is, 0 to 1. */
export function fraction(x: number, left: number, width: number): number {
  return width > 0 ? Math.min(1, Math.max(0, (x - left) / width)) : 0
}

export const SPEEDS = [0.75, 1, 1.25, 1.5, 2] as const
/** The next step up, and from the fastest back to the slowest. Also from a speed between two steps. */
export const nextSpeed = (s: number): number => SPEEDS.find((x) => x > s) ?? SPEEDS[0]
