import { useLayoutEffect, type RefObject } from 'react'
import { reducedMotion } from '../motion/reducedMotion'
import { springAt } from '../motion/spring'
import { everyFrame } from '../time/everyFrame'

/* The glass of the phone's bottom bar, as in an iOS tab bar. A finger that touches the bar calls it at once: it lifts
   into a lens, goes to the finger, follows it, and enlarges what is under it. Letting go opens the tab under it.

   At rest there is no lens: the glass is the current tab's own (`a::before`, Shell.css), so no measurement can put it beside its
   icon. The lens is drawn only while it moves, and it starts and ends with the look and the place of that glass. */

/** The lens at its largest, against a tab, and how much it enlarges what is in it. */
const GROW = 1.34
const ZOOM = 1.18
/** On its way to a tab or to a finger that just came down. */
const TRAVEL = { response: 0.3, damping: 0.8 }
/** Under a finger that it has reached: it stays with it. */
const FOLLOW = { response: 0.12, damping: 0.9 }
/** It has reached the finger when it is this near (px). */
const REACHED = 6
const LIFT = { response: 0.34, damping: 0.66 }
/** A page that does not open gives the glass back to the tab it came from after this long (ms). */
const PATIENCE = 1500

interface Lens {
  /** The tab it goes to or is over, by its link. */
  to: string
  x: number; v: number
  lift: number; liftV: number
  /** The finger is down: where it is in the bar. `caught`: the glass has reached it. */
  finger?: number; caught?: boolean
  still?: number
}

/** The lens of a bar that went away while it moved: the page that opens draws the bar again, and its lens goes on from there. `bar` is the
    id of the bar, because a phone page can also hold the Shell's own rail, hidden, which must not take it. */
let carried: { bar: string; lens: Lens; at: number } | undefined

const keyOf = (link: HTMLElement) => link.dataset.to ?? link.getAttribute('href') ?? ''

/** A tab's box in the bar, from the layout: a pressed tab is scaled, and the screen would show that. */
function boxOf(bar: HTMLElement, link: HTMLElement) {
  let left = 0
  let top = 0
  for (let el: HTMLElement | null = link; el && el !== bar; el = el.offsetParent as HTMLElement | null) { left += el.offsetLeft; top += el.offsetTop }
  return { left, top, width: link.offsetWidth, height: link.offsetHeight }
}

/** Puts the lens of the bar to work, and returns what takes it away. `pane` is where it is drawn, `list` the tabs. */
function runLens(bar: HTMLElement, pane: HTMLElement, list: HTMLElement): () => void {
  const tabs = () => [...list.querySelectorAll<HTMLElement>(':scope > li > a')].filter((a) => a.offsetWidth > 0)
  const current = () => tabs().find((a) => a.getAttribute('aria-current') === 'page')
  const named = (to: string) => tabs().find((a) => keyOf(a) === to)

  let lens: Lens | undefined
  let stop: (() => void) | undefined
  /** The finger that holds the lens. */
  let press: number | undefined
  // The browser's own click after a press belongs to the press: letting go has opened the tab.
  let swallow = false

  /** Where the glass goes for a finger at `x`: its middle under the finger, inside the bar, and the tab that it is then over. */
  const underFinger = (x: number) => {
    const all = tabs().map((a) => ({ a, box: boxOf(bar, a) }))
    const goal = Math.min(Math.max(x - all[0]!.box.width / 2, all[0]!.box.left), all[all.length - 1]!.box.left)
    const near = all.reduce((best, one) => (Math.abs(one.box.left - goal) < Math.abs(best.box.left - goal) ? one : best))
    return { x: goal, to: keyOf(near.a) }
  }

  const draw = (at: Lens, box: ReturnType<typeof boxOf>) => {
    const stretch = Math.min(Math.abs(at.v) / 7000, 0.16)
    const sx = (1 + (GROW - 1) * at.lift) * (1 + stretch)
    const sy = (1 + (GROW - 1) * at.lift) * (1 - stretch * 0.6)
    const zoom = 1 + (ZOOM - 1) * at.lift
    pane.style.width = `${box.width}px`
    pane.style.height = `${box.height}px`
    pane.style.transform = `translate(${at.x.toFixed(2)}px, ${box.top}px) scale(${sx.toFixed(4)}, ${sy.toFixed(4)})`
    pane.style.setProperty('--lift', Math.min(1, Math.max(0, at.lift)).toFixed(3))
    const copy = pane.firstElementChild as HTMLElement | null
    if (copy) {
      // The copy of the bar lies exactly over the bar, then grows around the middle of the lens.
      copy.style.transformOrigin = `${(at.x - list.offsetLeft + box.width / 2).toFixed(2)}px ${box.top - list.offsetTop + box.height / 2}px`
      copy.style.transform = `translate(${(list.offsetLeft - at.x).toFixed(2)}px, ${list.offsetTop - box.top}px) scale(${(zoom / sx).toFixed(4)}, ${(zoom / sy).toFixed(4)})`
    }
    // The bar itself is not seen through the lens: cut the same shape out of it.
    const w = (box.width * sx) / 2
    const h = (box.height * sy) / 2
    const r = Math.min(w, h)
    const cx = at.x - list.offsetLeft + box.width / 2
    const cy = box.top - list.offsetTop + box.height / 2
    const n = (value: number) => value.toFixed(2)
    list.style.clipPath = `path(evenodd, "M-99 -99H9999V999H-99Z M${n(cx - w + r)} ${n(cy - h)}H${n(cx + w - r)}A${n(r)} ${n(r)} 0 0 1 ${n(cx + w - r)} ${n(cy + h)}H${n(cx - w + r)}A${n(r)} ${n(r)} 0 0 1 ${n(cx - w + r)} ${n(cy - h)}Z")`
  }

  const rest = () => {
    stop?.()
    stop = undefined
    lens = undefined
    bar.dataset.lens = 'rest'
    pane.replaceChildren()
    list.style.clipPath = ''
  }

  const step = (now: number, seconds: number) => {
    const at = lens
    const link = at && named(at.to)
    if (!at || !link) { rest(); return false }
    const box = boxOf(bar, link)
    let goal = box.left
    if (at.finger !== undefined) {
      const under = underFinger(at.finger)
      goal = under.x
      if (Math.abs(at.x - goal) < REACHED) at.caught = true
      if (under.to !== at.to) { at.to = under.to; navigator.vibrate?.(5) }
    }
    const calm = reducedMotion()
    if (calm) { at.x = box.left; at.v = 0; at.lift = 0 }
    else {
      const moved = springAt(at.x - goal, at.v, seconds, at.caught ? FOLLOW : TRAVEL)
      at.x = goal + moved.x
      at.v = moved.v
      const up = at.finger !== undefined || Math.abs(at.x - goal) > 12 ? 1 : 0
      const lifted = springAt(at.lift - up, at.liftV, seconds, LIFT)
      at.lift = up + lifted.x
      at.liftV = lifted.v
    }
    draw(at, box)
    const still = at.finger === undefined && Math.abs(at.x - goal) < 0.3 && Math.abs(at.v) < 8 && Math.abs(at.lift) < 0.004 && Math.abs(at.liftV) < 0.1
    if (!still) { at.still = undefined; return true }
    if (link.getAttribute('aria-current') === 'page') { rest(); return false }
    at.still ??= now
    const home = current()
    if (now - at.still > PATIENCE) {
      if (!home) { rest(); return false }
      at.to = keyOf(home)
    }
    return true
  }

  const start = (from: Lens) => {
    lens = from
    const copy = list.cloneNode(true) as HTMLElement
    for (const el of [copy, ...copy.querySelectorAll('*')]) for (const name of ['id', 'href', 'data-to', 'aria-current', 'aria-label', 'style']) el.removeAttribute(name)
    copy.style.width = `${list.offsetWidth}px`
    copy.style.height = `${list.offsetHeight}px`
    pane.replaceChildren(copy)
    bar.dataset.lens = 'moving'
    const link = named(from.to)
    if (link) draw(from, boxOf(bar, link))
    stop?.()
    stop = everyFrame(step)
  }

  /** The lens as it is, or one that lifts from the current tab (from the tab itself where the page marks none). */
  const lift = (link: HTMLElement) => {
    if (lens) return lens
    const from = current() ?? link
    start({ to: keyOf(link), x: boxOf(bar, from).left, v: 0, lift: 0, liftV: 0 })
    return lens!
  }

  const inBar = (event: PointerEvent) => event.clientX - bar.getBoundingClientRect().left - bar.clientLeft

  const down = (event: PointerEvent) => {
    swallow = false
    const opensElsewhere = event.metaKey || event.ctrlKey || event.shiftKey
    if (!event.isPrimary || event.button !== 0 || opensElsewhere || !(event.target instanceof Node) || !list.contains(event.target)) return
    const x = inBar(event)
    const link = tabs().length ? named(underFinger(x).to) : undefined
    if (!link) return
    press = event.pointerId
    // So the finger can leave the bar and still hold the glass.
    try { bar.setPointerCapture(press) } catch { /* the finger is already gone */ }
    Object.assign(lift(link), { finger: x, caught: false })
  }
  const move = (event: PointerEvent) => {
    if (event.pointerId === press && lens) lens.finger = inBar(event)
  }
  const up = (event: PointerEvent) => {
    if (event.pointerId !== press) return
    press = undefined
    if (!lens) return
    const home = current()
    if (event.type === 'pointercancel') { if (home) lens.to = keyOf(home) }
    // From where it was let go: the last frame can be older than the finger's last move.
    else lens.to = underFinger(inBar(event)).to
    lens.finger = undefined
    lens.caught = false
    if (event.type === 'pointercancel') return
    swallow = true
    named(lens.to)?.click()
  }
  const click = (event: MouseEvent) => {
    if (swallow && event.isTrusted && event.detail > 0) { swallow = false; event.preventDefault(); event.stopPropagation(); return }
    const link = event.target instanceof Element ? event.target.closest<HTMLElement>('a') : null
    if (!link || !tabs().includes(link) || event.metaKey || event.ctrlKey || event.shiftKey || reducedMotion()) return
    // A keyboard press is a click too: the glass goes there the same way.
    if (link !== current() || lens) lift(link).to = keyOf(link)
  }
  const menu = (event: Event) => { if (press !== undefined || lens) event.preventDefault() }

  if (carried?.bar === bar.id) {
    if (performance.now() - carried.at < PATIENCE && named(carried.lens.to)) start(carried.lens)
    carried = undefined
  }

  bar.addEventListener('pointerdown', down)
  bar.addEventListener('pointermove', move)
  bar.addEventListener('pointerup', up)
  bar.addEventListener('pointercancel', up)
  bar.addEventListener('click', click, true)
  bar.addEventListener('contextmenu', menu)
  return () => {
    if (lens) carried = { bar: bar.id, lens: { ...lens, finger: undefined, caught: undefined }, at: performance.now() }
    rest()
    delete bar.dataset.lens
    bar.removeEventListener('pointerdown', down)
    bar.removeEventListener('pointermove', move)
    bar.removeEventListener('pointerup', up)
    bar.removeEventListener('pointercancel', up)
    bar.removeEventListener('click', click, true)
    bar.removeEventListener('contextmenu', menu)
  }
}

/** Gives the bar `nav` its lens, drawn in `glass` (an empty, aria-hidden element after the list). `on` is false where the bar is not the
    phone's bar. The tabs stay links: the lens opens one by a click on it. */
export function useTabLens(nav: RefObject<HTMLElement | null>, glass: RefObject<HTMLElement | null>, on = true) {
  useLayoutEffect(() => {
    const list = nav.current?.querySelector<HTMLElement>('.side-rail-list')
    if (on && nav.current && glass.current && list) return runLens(nav.current, glass.current, list)
  }, [nav, glass, on])
}
