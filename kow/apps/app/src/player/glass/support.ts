import { useSyncExternalStore } from 'react'

/** Why the player shows its plain buttons though liquid glass is on. */
export type GlassLimit = 'unsupported' | 'slow'

let limit: GlassLimit | null | undefined
const listeners = new Set<() => void>()

/** Whether this browser can draw the glass: WebGL2 on a real GPU. Asked once. */
function probe(): GlassLimit | null {
  const gl = document.createElement('canvas').getContext('webgl2', { failIfMajorPerformanceCaveat: true })
  if (!gl) return 'unsupported'
  gl.getExtension('WEBGL_lose_context')?.loseContext()
  return null
}
export const glassLimit = (): GlassLimit | null => (limit === undefined ? (limit = probe()) : limit)

/** What a player found out holds for this visit: until the page loads again, or the viewer turns the glass on again. */
export function setGlassLimit(next: GlassLimit | null): void {
  limit = next
  listeners.forEach((fn) => fn())
}
/** Turning the glass on again is a wish to try again. */
export const retryGlass = () => { limit = undefined; listeners.forEach((fn) => fn()) }

export const useGlassLimit = (): GlassLimit | null =>
  useSyncExternalStore((fn) => { listeners.add(fn); return () => listeners.delete(fn) }, glassLimit)

const WINDOW = 24
const SLOW_MS = 8 // a third of the time a 60 Hz screen has is ours at most, and half of it is far too much
const LOST_SHARE = 0.1
const FRAMES = 48

interface Frames { total: number; dropped: number }

/** Decides that the glass is too slow for this device. Two signs, each measured while the glass draws:
    - more than half of the last 24 drawings took more than 8 ms, on the CPU or (where the browser can tell) on the GPU;
    - the video lost 10 in 100 frames more than it loses with the controls hidden, over 2 seconds of film. A video whose
      share without glass is not known yet proves nothing. */
export class Pace {
  private times = { cpu: [] as number[], gpu: [] as number[] }
  private bare: Frames = { total: 0, dropped: 0 }
  private glazed: Frames = { total: 0, dropped: 0 }
  private last: Frames | undefined

  /** One drawing took `ms` on `clock`. Each has its own window: a fast CPU must not hide a slow GPU. True: too slow. */
  drew(clock: 'cpu' | 'gpu', ms: number): boolean {
    const times = this.times[clock]
    times.push(ms)
    if (times.length > WINDOW) times.shift()
    return times.length === WINDOW && times.filter((t) => t > SLOW_MS).length > WINDOW / 2
  }

  /** The counts of the video now, and whether the glass was drawn since the last call. True: too slow. */
  counted(now: Frames, glass: boolean): boolean {
    const { last } = this
    this.last = now
    if (!last || now.total < last.total) return false // the first call, or another video
    const sum = glass ? this.glazed : this.bare
    sum.total += now.total - last.total
    sum.dropped += now.dropped - last.dropped
    if (!glass || this.bare.total < FRAMES || this.glazed.total < FRAMES) return false
    const more = this.glazed.dropped / this.glazed.total - this.bare.dropped / this.bare.total
    this.glazed = { total: 0, dropped: 0 }
    return more > LOST_SHARE
  }
}
