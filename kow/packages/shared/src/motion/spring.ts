import { reducedMotion } from './reducedMotion'

/** A spring in the two numbers a person can picture: `response` is how long it takes to get there (seconds), `damping` is 1
    when it stops without passing its place, and less when it passes it a little. */
export interface Spring { response: number; damping: number }

/** The springs of KOW (MOTION.md). `travel`: a thing that makes room for another one. `settle`: a thing that was let go.
    `sheet`: a bottom sheet that comes, goes, or is let go: it does not pass its place. `bouncy`: a small thing that shows a choice, and passes its place by about an eighth of the way. */
export const SPRING = {
  travel: { response: 0.42, damping: 0.88 },
  settle: { response: 0.36, damping: 0.8 },
  sheet: { response: 0.45, damping: 0.95 },
  bouncy: { response: 0.4, damping: 0.55 },
} as const satisfies Record<string, Spring>

/** Where a spring is after `t` seconds, and its speed, when it starts `x` away from its place with the speed `v` (per second). */
export function springAt(x: number, v: number, t: number, { response, damping }: Spring): { x: number; v: number } {
  const w = (2 * Math.PI) / response
  const decay = damping * w
  const swing = w * Math.sqrt(1 - damping * damping)
  const b = (v + decay * x) / swing
  const fade = Math.exp(-decay * t)
  const cos = Math.cos(swing * t)
  const sin = Math.sin(swing * t)
  const at = fade * (x * cos + b * sin)
  return { x: at, v: -decay * at + fade * swing * (b * cos - x * sin) }
}

/** The seconds until a spring is nearer than `near` to its place for good. */
export function springTime(x: number, v: number, { response, damping }: Spring, near = 0.3): number {
  const decay = (damping * 2 * Math.PI) / response
  const swing = ((2 * Math.PI) / response) * Math.sqrt(1 - damping * damping)
  const reach = Math.hypot(x, (v + decay * x) / swing)
  return reach <= near ? 0 : Math.log(reach / near) / decay
}

interface Flight { animation: Animation; from: readonly number[]; speed: readonly number[]; spring: Spring; delay: number }
const flights = new WeakMap<Element, Flight>()

/** How far an element that glides still is from its place, and its speed (per second). Zeros for one that rests. */
export function glideAt(el: Element, size = 2): { from: number[]; speed: number[] } {
  const flight = flights.get(el)
  const now = flight?.animation.currentTime
  if (!flight || typeof now !== 'number') return { from: Array(size).fill(0) as number[], speed: Array(size).fill(0) as number[] }
  const t = Math.max(0, now - flight.delay) / 1000
  const at = flight.from.map((x, i) => springAt(x, flight.speed[i] ?? 0, t, flight.spring))
  return { from: at.map((a) => a.x), speed: at.map((a) => a.v) }
}

/** Ends a glide: the element is in its place at once. */
export function stopGlide(el: Element) {
  flights.get(el)?.animation.cancel()
  flights.delete(el)
}

/** Lets an element glide to its place on a spring. `from` is how far it is from there, `speed` how fast it moves, and `frame`
    writes those distances, and the speeds, as CSS (write a transform: then the browser moves it without a layout). A new glide takes the place
    of one that still runs, so pass on what `glideAt` says and the movement has no jump and no stop. Under reduced motion,
    or without the Web Animations API, the element is in its place at once. */
export function glide(el: Element, { from, speed = [], spring, frame, delay = 0, near }: {
  from: readonly number[]
  speed?: readonly number[]
  spring: Spring
  frame: (values: number[], speeds: number[]) => Keyframe
  /** Milliseconds before it starts. */
  delay?: number
  /** How near to its place (in the unit of `from`) the movement ends. */
  near?: number
}): Animation | undefined {
  stopGlide(el)
  if (reducedMotion() || typeof el.animate !== 'function') return undefined
  const seconds = Math.min(1.2, Math.max(0, ...from.map((x, i) => springTime(x, speed[i] ?? 0, spring, near))))
  if (seconds === 0) return undefined
  const steps = Math.ceil(seconds * 60)
  const frames = Array.from({ length: steps + 1 }, (_, n) => {
    const at = from.map((x, i) => (n === steps ? { x: 0, v: 0 } : springAt(x, speed[i] ?? 0, (n / steps) * seconds, spring)))
    return frame(at.map((a) => a.x), at.map((a) => a.v))
  })
  const animation = el.animate(frames, { duration: seconds * 1000, easing: 'linear', delay, fill: 'backwards' })
  flights.set(el, { animation, from, speed, spring, delay })
  animation.onfinish = () => { if (flights.get(el)?.animation === animation) flights.delete(el) }
  return animation
}
