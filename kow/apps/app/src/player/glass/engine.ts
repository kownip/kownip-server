import { everyFrame } from '@kow/shared'
import { samePanes, unturned, pictureIn, sizeOf, type Pane } from './geometry'
import { GlassRenderer, NoWebGL, PictureEmpty, PictureRefused, type Scene } from './renderer'
import { glassParams, type GlassLook } from './settings'
import type { GlassSource } from './sources'
import { Pace, type GlassLimit } from './support'

/** The buttons that get glass. */
const BUTTONS = '.pl-btn[data-material="control"]'
const STILL_MS = 120 // the buttons are at rest when nothing moved for this long
const MOVES = /^(all|opacity|visibility|transform|scale|translate|rotate|zoom|width|height|min-width|gap|margin|padding|left|top|right|bottom)/
const EMPTIES = 48 // so many frames without a picture: this browser does not give one
const LOSSES = 2 // a context that is lost more often than this does not come back

export interface GlassHosts {
  /** The elements that hold the buttons. Each gets `data-glass` while the glass is drawn: their own paint is off then. */
  hosts: HTMLElement[]
  /** The fades under the controls (PlayerHost.css), in the full player and on the stage. */
  fades: Scene['fades']
}

/** Draws the glass of the buttons in `hosts` in `place`, which lies over the picture and under the buttons. Each start makes a canvas of its
    own there: one that gave its context back cannot get a new one.
    - The picture is read again only for a new frame, and only while a button shows. With every button hidden, nothing runs.
    - The buttons are measured only while something can move them: a transition, an animation, a new size or a new button.
    - `onLimit` gets the reason when it gives up. `onLive` says whether the glass is drawn now. */
export function startGlass(place: HTMLElement, source: GlassSource, first: GlassHosts, look: GlassLook, on: { live: (live: boolean) => void; limit: (limit: GlassLimit) => void }) {
  const canvas = document.createElement('canvas')
  canvas.hidden = true
  place.append(canvas)
  let { hosts, fades } = first
  let params = glassParams(look)
  let renderer: GlassRenderer | undefined
  let buttons: HTMLElement[] = []
  let panes: Pane[] = []
  let scene: Pick<Scene, 'w' | 'h' | 'seen'> & { picture: Pane } | undefined
  let running: (() => void) | undefined
  let unwatch: (() => void) | undefined
  let movingUntil = 0
  let stale = true // the list of buttons
  let fresh = true // a frame that is not on the GPU yet
  let dirty = true
  let live = false
  let refused = false
  let empties = 0
  let stopped = false
  let losses = 0
  let drawn = 0
  const pace = new Pace()

  const mark = () => { for (const host of hosts) host.toggleAttribute('data-glass', live) }
  const setLive = (next: boolean) => {
    if (canvas.hidden === next) canvas.hidden = !next
    if (live === next) return
    live = next
    mark()
    on.live(next)
  }
  const giveUp = (limit: GlassLimit) => { stop(); on.limit(limit) }

  const measure = () => {
    if (stale) {
      stale = false
      buttons = hosts.flatMap((host) => [...host.querySelectorAll<HTMLElement>(BUTTONS)])
      sizes.disconnect()
      for (const el of [place, ...buttons]) sizes.observe(el)
    }
    const frame = place.getBoundingClientRect()
    const w = place.clientWidth, h = place.clientHeight
    if (!w || !h || !frame.width) { panes = []; return }
    const k = w / frame.width // the player is scaled a little while it opens
    const box = (r: DOMRect) => ({ x: (r.left - frame.left) * k, y: (r.top - frame.top) * k, w: r.width * k, h: r.height * k })
    const now: Pane[] = []
    for (const el of buttons) {
      const css = getComputedStyle(el)
      let alpha = css.visibility === 'visible' ? Number(css.opacity) : 0
      for (let up = el.parentElement; alpha > 0 && up && !hosts.includes(up); up = up.parentElement) alpha *= Number(getComputedStyle(up).opacity)
      if (!(alpha > 0.004)) continue
      const rect = el.getBoundingClientRect()
      if (rect.width > 0) now.push({ ...unturned(box(rect), css.transform), alpha })
    }
    const seen = Number(getComputedStyle(source.element).opacity)
    const picture = { ...box(source.element.getBoundingClientRect()), alpha: seen }
    if (samePanes(now, panes) && scene?.w === w && scene.h === h && samePanes([picture], [scene.picture])) return
    panes = now
    scene = { w, h, seen, picture }
    dirty = true
    movingUntil = Math.max(movingUntil, performance.now() + STILL_MS)
  }

  const draw = () => {
    if (!renderer || !scene) return
    const { w, h, seen } = scene
    const from = refused ? undefined : source.picture()
    const picture = from ? pictureIn(scene.picture, from.w, from.h) : scene.picture
    const begin = performance.now()
    const gpu = renderer.timed(() => {
      if (from && fresh) renderer!.take(from, params.sigma * sizeOf(picture), picture.h)
      renderer!.draw({ w, h, dpr: window.devicePixelRatio || 1, picture, seen, fades, panes, params })
    })
    fresh = dirty = false
    const slow = [pace.drew('cpu', performance.now() - begin), ...gpu.map((ms) => pace.drew('gpu', ms))]
    if (slow.includes(true)) giveUp('slow')
  }

  /** Call it before `unwatch` changes: that says whether the glass was drawn up to here. `panes` can be of now already. */
  const count = () => {
    const frames = source.frames?.()
    if (frames && pace.counted(frames, live && !!unwatch)) giveUp('slow')
  }

  /** No button shows: nothing runs until something stirs. */
  const rest = () => {
    unwatch?.()
    unwatch = undefined
  }

  /** Before a paint. True: once more before the next one. */
  const step = (now: number): boolean => {
    if (stopped || refused || !renderer) return false
    const moving = now < movingUntil
    if (moving || stale) measure()
    const shown = panes.length > 0
    if (shown !== !!unwatch) {
      count() // up to here the controls were hidden, or shown
      if (stopped) return false
      if (shown) {
        fresh = true
        unwatch = source.watch(() => { fresh = true; wake() })
      } else {
        rest()
        canvas.hidden = true
      }
    }
    if (shown && (fresh || dirty)) {
      try { draw() } catch (e) {
        if (e instanceof PictureEmpty && ++empties < EMPTIES) { // the next frame can have one
          setLive(false)
          return false
        }
        if (!(e instanceof PictureRefused || e instanceof PictureEmpty)) throw e
        // Until another video comes in: the plain buttons.
        refused = true
        rest()
        setLive(false)
        return false
      }
      if (stopped) return false
      setLive(true)
      if (++drawn % 48 === 0) count()
    }
    return performance.now() < movingUntil
  }
  const wake = () => {
    if (stopped || running) return
    running = everyFrame((now) => {
      const again = step(now)
      if (!again) running = undefined
      return again
    })
  }
  /** Something can have moved, shown or hidden a button. */
  const stir = () => { movingUntil = performance.now() + STILL_MS; wake() }

  const sizes = new ResizeObserver(stir)
  const added = new MutationObserver((records) => {
    // The clock's text changes all the time. Only a button that comes, goes or gets other text matters.
    const matters = records.some(({ type, target, addedNodes, removedNodes }) =>
      type === 'characterData' ? target.parentElement?.closest(BUTTONS) : [...addedNodes, ...removedNodes].some((n) => n instanceof Element || (target as Element).closest?.(BUTTONS)))
    if (matters) { stale = true; stir() }
  })
  const marked = new MutationObserver(stir)
  let off = new AbortController()
  const attach = () => {
    const { signal } = off
    const onMove = (e: Event) => { if (MOVES.test((e as TransitionEvent).propertyName ?? 'all')) stir() }
    for (const host of hosts) {
      for (const type of ['transitionrun', 'transitionstart', 'transitionend', 'transitioncancel', 'animationstart', 'animationend', 'animationcancel']) host.addEventListener(type, onMove, { signal })
      // Without transitions (Reduce motion) only these tell that `:hover` and `:focus-within` changed.
      for (const type of ['pointerenter', 'pointerleave', 'focusin', 'focusout']) host.addEventListener(type, stir, { signal })
      added.observe(host, { childList: true, characterData: true, subtree: true })
      marked.observe(host, { attributes: true })
    }
  }
  const detach = () => {
    off.abort()
    off = new AbortController()
    added.disconnect()
    marked.disconnect()
  }

  const build = () => {
    try { renderer = new GlassRenderer(canvas) } catch (e) {
      if (!(e instanceof NoWebGL)) throw e
      giveUp('unsupported')
    }
  }
  const onLost = (e: Event) => {
    e.preventDefault() // so that the browser gives it back
    renderer = undefined
    rest()
    setLive(false)
    if (++losses > LOSSES) giveUp('unsupported')
  }
  const onBack = () => { build(); panes = []; scene = undefined; fresh = true; stir() }
  const offNew = source.follow?.(() => { refused = false; empties = 0; renderer?.forget(); fresh = true; stir() })
  canvas.addEventListener('webglcontextlost', onLost)
  canvas.addEventListener('webglcontextrestored', onBack)

  function stop() {
    if (stopped) return
    stopped = true
    running?.()
    rest()
    offNew?.()
    detach()
    sizes.disconnect()
    canvas.removeEventListener('webglcontextlost', onLost)
    canvas.removeEventListener('webglcontextrestored', onBack)
    renderer?.dispose()
    renderer = undefined
    setLive(false)
    canvas.remove()
  }

  build()
  if (!stopped) {
    attach()
    stir()
  }
  return {
    stop,
    /** The viewer changed the look: it shows at once. */
    setLook(next: GlassLook) { params = glassParams(next); fresh = dirty = true; wake() },
    setHosts(next: GlassHosts) {
      if (stopped) return
      detach()
      for (const host of hosts) if (!next.hosts.includes(host)) host.removeAttribute('data-glass')
      ;({ hosts, fades } = next)
      mark()
      stale = dirty = true
      attach()
      stir()
    },
  }
}
export type Glass = ReturnType<typeof startGlass>
