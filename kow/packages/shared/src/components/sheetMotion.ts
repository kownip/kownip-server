import { afterTransition } from '../motion/afterTransition'
import { SPRING, glide, glideAt, stopGlide } from '../motion/spring'

/** `y`: a bottom sheet, which comes from below. `x`: a page, which comes from the right. */
export type SheetAxis = 'y' | 'x'

/** The movement of a bottom sheet or a page (Drawer.tsx), as a sheet of a phone's own apps moves: on a spring that takes the finger's speed
    when it is let go, with the dim of the page behind it bound to its place. Places are in percent of its height (of its width for a page): 0 is in its
    place, 100 is out of the screen (more for a panel that does not stand on the bottom edge: `below`). Only `translate` and `opacity` change, and they are written on the two elements
    themselves: a custom property would make the browser restyle everything in the sheet on each step of a drag. */
export function sheetMotion(panel: HTMLElement, backdrop: HTMLElement | null, axis: SheetAxis = 'y') {
  let place = 0
  const at = (percent: number) => (axis === 'x' ? `${percent}% 0` : `0 ${percent}%`)
  /** Where it is out of the screen. */
  const below = () => { if (axis === 'x') return 100; const h = panel.offsetHeight; return h ? Math.max(100, ((window.innerHeight - panel.offsetTop) / h) * 100) : 100 }
  const dim = (to: number) => String(1 - Math.min(100, Math.max(0, to)) / 100)
  const put = (to: number) => {
    place = to
    panel.style.translate = to ? at(to) : ''
    if (backdrop) backdrop.style.opacity = to ? dim(to) : ''
  }
  /** From where it is to `to`, at `speed` (percent per second). Undefined when nothing moves (reduced motion). */
  const go = (to: number, speed: number, near: number) => {
    const from = [place - to]
    put(to)
    if (backdrop) glide(backdrop, { from, speed: [speed], spring: SPRING.sheet, near, frame: ([x = 0]) => ({ opacity: dim(to + x) }) })
    return glide(panel, { from, speed: [speed], spring: SPRING.sheet, near, frame: ([x = 0]) => ({ translate: at(to + x) }) })
  }
  return {
    /** Comes in from out of the screen. Settles when it stands in its place, and fails when something stops it. The backdrop has its own fade (Drawer.css). */
    enter: async () => { await glide(panel, { from: [below()], spring: SPRING.sheet, near: 0.05, frame: ([x = 0]) => ({ translate: at(x) }) })?.finished },
    /** A finger takes hold of it, also in the middle of a movement. Returns where it is. */
    hold: () => {
      const { from: [x = 0] } = glideAt(panel, 1)
      stopGlide(panel)
      if (backdrop) stopGlide(backdrop)
      put(place + x)
      return place
    },
    put,
    /** Goes back to its place. Settles when it stands there, and fails when something stops it. */
    settle: async (speed = 0) => { await go(0, speed, 0.05)?.finished },
    /** Goes out of the screen, then calls `done` (at once when nothing moves). Returns a cancel function. */
    leave: (speed: number, done: () => void) => {
      const from = place
      const move = go(below(), speed, 1)
      if (!move && axis === 'x') {
        // Nothing slides (reduced motion): the page fades where it is.
        put(from)
        panel.setAttribute('data-fading', '')
        return afterTransition(panel, 'opacity', done)
      }
      if (!move) { done(); return () => undefined }
      let live = true
      void move.finished.then(() => { if (live) done() }, () => undefined)
      return () => { live = false }
    },
  }
}
