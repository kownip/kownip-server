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

const TRIES = 2
let slow = 0 // how many times it was too slow since the viewer last turned it on

/** What a player found out. It holds until the page loads again, until the viewer turns the glass on again, or, for the first `slow`,
    until another film (`anotherFilm`). */
export function setGlassLimit(next: GlassLimit | null): void {
  if (next === 'slow') slow++
  limit = next
  listeners.forEach((fn) => fn())
}
const probeAgain = () => { limit = undefined; listeners.forEach((fn) => fn()) }
/** Turning the glass on again is a wish to try again. */
export const retryGlass = () => { slow = 0; probeAgain() }
/** Another film or stream came in. The device can have been busy with something else, so the first `slow` is not the last word: the
    glass is tried once more. The second one stays, so that a slow device does not stutter in each film. */
export const anotherFilm = () => { if (limit === 'slow' && slow < TRIES) probeAgain() }

export const useGlassLimit = (): GlassLimit | null =>
  useSyncExternalStore((fn) => { listeners.add(fn); return () => listeners.delete(fn) }, glassLimit)

const WINDOW = 24
const SLOW_MS = 8 // a third of the time a 60 Hz screen has is ours at most, and half of it is far too much
const LOST_SHARE = 0.1
const FRAMES = 48
const BAD_WINDOWS = 2
const BARE_FRAMES = 480 // about 20 seconds: older film counts less and less

export interface Count { total: number; dropped: number }
export interface Frames extends Count {
  /** The counts when the steady play of now began; undefined while the video does not play steadily (sources.ts). */
  steady?: Count
  /** The size and the speed of the film. Its losses without glass are only known for the same kind. */
  kind?: string
}
const none = (): Count => ({ total: 0, dropped: 0 })
const share = (f: Count) => f.dropped / f.total

/** Decides that the glass is too slow for this device. Two signs, each measured while the glass draws:
    - more than half of the last 24 drawings took more than 8 ms, on the CPU or (where the browser can tell) on the GPU;
    - the video lost 10 in 100 frames more than it loses with the controls hidden, in two windows of 48 frames after each other. Not each
      cost of the glass is on the two clocks (the browser also puts the canvas on the film), and most browsers do not tell the GPU's time.
    The glass is the cause of a loss only while the video plays steadily: a video that waited for data loses the frames that are late by
    then, with glass and without. So only the frames of steady play count. A video whose share without glass is not known yet proves
    nothing. */
export class Pace {
  private times = { cpu: [] as number[], gpu: [] as number[] }
  private bare = none()
  private glazed = none()
  private bad = 0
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
    if (last && (now.total < last.total || now.kind !== last.kind)) { // another video, or another stream of it
      this.bare = none()
      this.glazed = none()
      this.bad = 0
      return false
    }
    if (!last || !now.steady) return false
    const from = last.total > now.steady.total ? last : now.steady
    const sum = glass ? this.glazed : this.bare
    sum.total += now.total - from.total
    sum.dropped += now.dropped - from.dropped
    if (!glass) {
      if (sum.total > BARE_FRAMES) { sum.total /= 2; sum.dropped /= 2 }
      return false
    }
    if (sum.total < FRAMES) return false
    this.glazed = none()
    this.bad = this.bare.total >= FRAMES && share(sum) - share(this.bare) > LOST_SHARE ? this.bad + 1 : 0
    return this.bad >= BAD_WINDOWS
  }
}
