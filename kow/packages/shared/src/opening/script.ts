// The opening animation of a fresh start, as numbers: the chevron is painted, light draws the glass bar, the chevron flies
// into it like an arrow, the name comes out of the glass, and a puff of the scheme's colours opens and leaves the app's
// backdrop behind. Times are in milliseconds, lengths in units of the mark (a 120-unit box; 375 of them are a phone's width).
// The same numbers as in the app for iPhone and iPad (OpeningScript.swift): change both together.

/** The first 150 ms of the design are empty, so the animation starts here. */
export const START = 150
/** The chevron meets the glass. */
export const HIT = 1090
/** The logo has been seen as a whole, and may go. The colours still come up until 2540. */
export const LEAVE = 2250
/** With reduced motion the finished logo fades in, and may go this long after the start. */
export const STILL_LENGTH = 900
/** This long after the start it goes in any case. */
export const LONGEST = 4000
/** All sizes of the light are parts of the sketch's width. */
export const SKETCH_WIDTH = 375
/** Not much larger on a wide window than on a phone. */
export const unitFor = (width: number) => Math.min(width, 520) / SKETCH_WIDTH

export const OUT = 'cubic-bezier(.23,1,.32,1)'
const IN_OUT = 'cubic-bezier(.77,0,.175,1)'
const SOFT = 'cubic-bezier(.33,1,.68,1)'
const STRIKE = 'cubic-bezier(.6,.05,.95,.6)'
/** 3t² - 2t³, as a shader's smoothstep. */
const SMOOTH = 'cubic-bezier(.3333,0,.6667,1)'

/** A moment of a movement. What a frame leaves out keeps its usual value: no move, full size, no turn. */
export interface Frame {
  /** The part of the track's time, 0 to 1. Without it the frames lie evenly. */
  at?: number
  /** The curve to the next frame. */
  ease?: string
  x?: number
  y?: number
  wide?: number
  high?: number
  turn?: number
  opacity?: number
}
/** One movement of one layer. Before `from` its first frame holds, and after `length` its last. */
export interface Track { from: number; length: number; ease?: string; frames: Frame[] }

const mix = (from: number, to: number, part: number) => from + (to - from) * part
const smooth = (from: number, to: number, value: number) => {
  const part = Math.min(1, Math.max(0, (value - from) / (to - from)))
  return part * part * (3 - 2 * part)
}
const round = (value: number) => +value.toFixed(4)

// MARK: The logo

/** Each of the two strokes of the chevron, from the middle of its first cap to the middle of its last. */
export const STROKE = Math.hypot(31.75, 31.75)
// The painted part grows from 0 to 0.07 to 1. The first stroke is whole at a half of it.
const CORNER = mix(0.08, 1, (0.5 - 0.07) / 0.93)
/** A stroke is a window with the pen's round end that slides open, and its colour slides the other way (`back`) and so stands still. */
const strokes = (sign: number): Track[] => [
  [{ x: -STROKE }, { at: 0.08, x: -0.86 * STROKE }, { at: CORNER, x: 0 }, { x: 0 }],
  // Not there at all before the pen is at the corner.
  [{ x: -2 * STROKE }, { at: CORNER, x: -2 * STROKE }, { at: CORNER, x: -STROKE }, { x: 0 }],
].map((frames) => ({ from: 200, length: 560, ease: IN_OUT, frames: frames.map((f) => ({ ...f, x: sign * f.x })) }))

/** The line of light around the bar, clockwise from the middle of the top: a quarter, a side, the half below, a side, a
    quarter. A straight part slides in and a round one turns in, so nothing has to be drawn again while it grows. None is
    there before its turn: the edge of its window would show a little of it. */
const ARC = Math.PI * 4
const SIDE = 68
const LINE = 4 * ARC + 2 * SIDE
function line(before: Frame, start: number, length: number): Track {
  // The first hundredth is there when the line appears.
  const at = (way: number) => Math.min(1, Math.max(0, (way / LINE - 0.01) / 0.99))
  const [first, last] = [at(start), at(start + length)]
  const whole: Frame = 'turn' in before ? { turn: 0 } : { y: 0 }
  return { from: 360, length: 480, ease: IN_OUT, frames: [{ ...before, opacity: 0 }, { ...before, at: first, opacity: 0 }, { ...before, at: first, opacity: 1 }, { ...whole, at: last, opacity: 1 }, { ...whole, opacity: 1 }] }
}

const recoil = (frames: Frame[]): Track => ({ from: 1086, length: 560, ease: 'ease-out', frames })

/** Every layer of the logo that moves. */
export const LOGO = {
  paint: { from: 200, length: 560, ease: IN_OUT, frames: [{ opacity: 0 }, { at: 0.08, opacity: 1 }, { opacity: 1 }] },
  strokes: strokes(1),
  back: strokes(-1),
  flight: {
    from: 745, length: 345, frames: [{ x: -62, ease: SOFT }, { at: 265 / 345, x: -94, ease: STRIKE }, { x: 8 }],
  },
  recoil: { from: HIT, length: 560, ease: OUT, frames: [{ x: 0 }, { at: 0.07, x: 0 }, { at: 0.35, x: -15 }, { x: -8 }] },
  light: { from: 340, length: 700, frames: [{ opacity: 0 }, { at: 20 / 700, opacity: 1 }, { at: 500 / 700, opacity: 1, ease: SOFT }, { opacity: 0 }] },
  line: [
    line({ turn: -90 }, 0, ARC),
    line({ y: -(SIDE + 4) }, ARC, SIDE),
    line({ turn: -180 }, ARC + SIDE, 2 * ARC),
    line({ y: SIDE + 4 }, 3 * ARC + SIDE, SIDE),
    line({ turn: -90 }, 3 * ARC + 2 * SIDE, ARC),
  ],
  glass: { from: 700, length: 290, ease: IN_OUT, frames: [{ opacity: 0 }, { opacity: 1 }] },
  // The glass takes the push: aside, narrow and high, and back.
  bar: recoil([
    { x: 0, wide: 1, high: 1 }, { at: 0.13, x: 17, wide: 0.72, high: 1.1 }, { at: 0.42, x: -5, wide: 1.1, high: 0.96 },
    { at: 0.7, x: 2, wide: 0.97, high: 1.01 }, { x: 0, wide: 1, high: 1 },
  ]),
  sheen: { from: HIT, length: 420, ease: IN_OUT, frames: [{ y: -60 }, { y: 100 }] },
  // The mark stands in the middle until the name needs its place.
  lockup: { from: 1112, length: 520, ease: OUT, frames: [{ x: 134 }, { x: 0 }] },
  name: { from: 1112, length: 520, ease: OUT, frames: [{ x: -236 }, { x: 0 }] },
  // The whole logo feels the hit.
  jolt: {
    from: 1088, length: 460, ease: 'ease-out', frames: [
      { x: 0, y: 0, wide: 1, high: 1 }, { at: 0.12, x: 5, y: -1, wide: 1.035, high: 1.035 }, { at: 0.28, x: -3, y: 1, wide: 1.02, high: 1.02 },
      { at: 0.46, x: 1.5, y: 0, wide: 1.01, high: 1.01 }, { at: 0.7, x: -1, y: 1, wide: 1.005, high: 1.005 }, { x: 0, y: 0, wide: 1, high: 1 },
    ],
  },
} satisfies Record<string, Track | Track[]>

/** Not ready yet: the light runs down the glass again from time to time. For ever. */
export const SHIMMER: Track = { from: LEAVE, length: 1500, frames: [{ y: -60, ease: IN_OUT }, { at: 620 / 1500, y: 100 }, { y: 100 }] }

// MARK: The light

/** The puff at the hit, in two parts: how large it becomes and how fast its light goes. The brightest light that each
    picture has to show is its peak. */
export const PUFF = { size: [0.06, 0.62], light: 0.17, fade: 4.2, rise: 0.05, peak: 0.14, lean: 0.45 } as const
export const CORE = { size: [0.035, 0.1], light: 0.55, fade: 9, rise: 0.03, peak: 0.4, lean: 0.08 } as const
export type Light = typeof PUFF | typeof CORE

/** Light is added as light, and only the result is a colour of the screen. */
export const tone = (light: number) => (1 - Math.exp(-1.35 * light)) ** (1 / 2.2)
/** The radius of a light when it is largest. */
export const largest = (light: Light) => light.size[0] + light.size[1]
const lightAt = (light: Light, since: number) => light.light * Math.exp(-light.fade * since) * smooth(0, light.rise, since)

/** The light as a picture that grows, with 1 for its largest size. Two lights together are much less bright for the eye
    than the sum of both, so `over` is the light that lies under this one. */
export function puffTrack(light: Light, over?: Light): Track {
  const [steps, seconds] = [36, 2.2]
  return {
    from: HIT, length: seconds * 1000,
    // Most of it happens at the start.
    frames: Array.from({ length: steps + 1 }, (_, i) => {
      const since = seconds * (i / steps) ** 2
      const size = round((light.size[0] + light.size[1] * (1 - Math.exp(-5.5 * since))) / largest(light))
      const under = over ? lightAt(over, since) : 0
      const opacity = (tone(lightAt(light, since) + under) - tone(under)) / (1 - tone(under)) / tone(light.peak)
      return { at: (i / steps) ** 2, wide: size, high: size, opacity: i === steps ? 0 : round(Math.min(1, opacity)) }
    }),
  }
}

/** The app's backdrop comes up, its three colours together. In light, and the screen counts in steps of the eye. */
export const GROUND: Track = {
  from: HIT + 220, length: 1230,
  frames: Array.from({ length: 25 }, (_, i) => ({ opacity: round(smooth(0, 1, i / 24) ** (1 / 2.2)) })),
}
/** Behind the name the light is a little weaker. */
export const SHADE: Track = {
  from: HIT + 80, length: 1820,
  frames: [{ opacity: 0, ease: SMOOTH }, { at: 220 / 1820, opacity: 1 }, { at: 1120 / 1820, opacity: 1, ease: SMOOTH }, { opacity: 0 }],
}

// MARK: Reduced motion

export const STILL_LOGO: Track = { from: START, length: 350, frames: [{ opacity: 0 }, { opacity: 1 }] }
export const STILL_GROUND: Track = { from: START, length: 700, frames: [{ opacity: 0 }, { opacity: 1 }] }

// MARK: When

export interface PageStart {
  /** `location.hash` and `location.search`. */
  hash: string
  search: string
  /** What this tab remembers of the opening (`OPENING_KEY`), or null. */
  remembered: string | null
  /** The browser loads the page again. */
  reload: boolean
  /** A program drives the browser: a test. */
  automated: boolean
}

/** The key in `sessionStorage`. `seen` once the tab has loaded the app; a browser test that wants the opening puts `play` there. */
export const OPENING_KEY = 'kownip.opening'

/** Whether this start of the page has the opening: once for each tab, at Home or at the sign-in page, never through a link to
    another page. A browser test does not see it unless it asks for it. */
export function playsOpening({ hash, search, remembered, reload, automated }: PageStart): boolean {
  if (reload || search || !['', '#', '#/', '#/login'].includes(hash)) return false
  return automated ? remembered === 'play' : remembered !== 'seen'
}
