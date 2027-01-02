import { afterSilence } from '../time/afterSilence'
import { reducedMotion } from './reducedMotion'
import { tokenMs } from './time'

/** The press of everything that can be clicked: in while the pointer is down, and a spring back when it goes up. One listener on
    the page draws it, so no component writes a press of its own (MOTION.md, "The press"). */

/** What a press can land on. The innermost one wins, so a button in a row presses the button and not the row. A field is in
    the list to keep a click in it from pressing the row around it. */
const PRESSABLE = [
  '[data-press]', 'a[href]', 'button', 'summary', 'input', 'select', 'textarea',
  'label:has(input:is([type="checkbox"], [type="radio"], [type="file"]))',
  ...['button', 'link', 'tab', 'switch', 'checkbox', 'radio', 'option', 'menuitem', 'menuitemradio', 'menuitemcheckbox'].map((role) => `[role="${role}"]`),
].join(',')
const OFF = ':disabled, [aria-disabled="true"], [data-press="none"]'
const TICK = 'input:is([type="checkbox"], [type="radio"])'
const FIELD = 'input, select, textarea'

/** How long a finger rests before it counts as a press (ms). A scroll or a swipe starts sooner, and shows no press. */
const REST_MS = 90
/** A finger that moves this far is a drag and not a press (px): the slop of the gestures. */
const SLOP = 10
/** A button gives way by this share of its size, and a large card or a row by no more than this many pixels. */
const SHARE = 0.08
const MOST_PX = 10

/** The size that `el` is pressed to, as a part of its own size. */
export function pressedScale(el: Element): number {
  const { width, height } = el.getBoundingClientRect()
  return 1 - Math.min(SHARE, MOST_PX / Math.max(width, height, 1))
}

interface Moved { el: HTMLElement; /** Where it shrinks to, when that is not its own `transform-origin`. */ origin?: string; /** A link in the middle of a text cannot change its size, so it dims. */ dims?: boolean }

/** A link whose `::after` lies over its whole card. The card is pressed: a scaled link would pull that area back to its own
    words, and the click would miss it. */
function stretchedOver(el: HTMLElement): HTMLElement | undefined {
  if (getComputedStyle(el).position !== 'static') return undefined
  const after = getComputedStyle(el, '::after')
  return after.position === 'absolute' && after.content !== 'none' && el.offsetParent instanceof HTMLElement ? el.offsetParent : undefined
}

const words = (el: Element) => el.textContent.trim()

/** The piece that the press of `hit` moves. */
function movedBy(hit: HTMLElement, x: number, y: number): Moved {
  const part = hit.querySelector<HTMLElement>('[data-press-part]')
  if (part?.closest(PRESSABLE) === hit) return { el: part }
  const el = (hit.dataset.press === 'parent' ? hit.parentElement : hit.matches(TICK) ? hit.closest('label') ?? hit.parentElement : stretchedOver(hit)) ?? hit
  const box = el.getBoundingClientRect()
  if (el === hit && getComputedStyle(hit).display === 'inline') {
    // CSS cannot scale inline text. The block around it can, when it holds nothing else.
    let around = hit.parentElement
    while (around && getComputedStyle(around).display === 'inline') around = around.parentElement
    if (!around || words(around) !== words(hit)) return { el: hit, dims: true }
    const outer = around.getBoundingClientRect()
    return { el: around, origin: `${box.x + box.width / 2 - outer.x}px ${box.y + box.height / 2 - outer.y}px` }
  }
  // At its very edge a button would shrink away from under the pointer, and the click would miss it. There it shrinks to the pointer.
  const by = pressedScale(el)
  const hold = (at: number, from: number, size: number) => (Math.abs(at - from - size / 2) >= (size / 2) * by - 1 ? at - from : undefined)
  const left = hold(x, box.x, box.width)
  const top = hold(y, box.y, box.height)
  return { el, origin: left === undefined && top === undefined ? undefined : `${left ?? box.width / 2}px ${top ?? box.height / 2}px` }
}

const times = (scale: string, by: number) => (scale === 'none' ? String(by) : scale.split(' ').map((n) => Number(n) * by).join(' '))

/** Presses `hit` in, and returns the call that lets it go. A release that comes early waits until the press is all the way in,
    so a quick click shows too. */
function pressIn(hit: HTMLElement, x: number, y: number): () => void {
  const { el, origin, dims } = movedBy(hit, x, y)
  hit.setAttribute('data-pressed', '')
  const fixed = origin ? { transformOrigin: origin } : {}
  const style = getComputedStyle(el)
  const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || 'ease-out'
  const to = dims ? { opacity: 0.6 } : { scale: times(style.scale || 'none', pressedScale(el)) }
  // An animation and not a transition: each component has a `transition` of its own, which would switch this one off.
  const press = el.animate([{ offset: 0, ...fixed }, { offset: 1, ...fixed, ...to }], { duration: tokenMs('--dur-instant'), easing: token('--ease-out'), fill: 'forwards' })
  return () => {
    const back = () => {
      hit.removeAttribute('data-pressed')
      const now = getComputedStyle(el)
      const from = dims ? { opacity: now.opacity } : { scale: now.scale === 'none' ? '1' : now.scale }
      // No end is named, so it goes back to what the page's styles say by then.
      el.animate([{ offset: 0, ...fixed, ...from }, { offset: 1, ...fixed }], { duration: tokenMs('--dur-slow'), easing: token(dims ? '--ease-soft' : '--ease-press') })
      press.cancel()
    }
    press.finished.then(back, () => hit.removeAttribute('data-pressed'))
  }
}

/** Call once at start-up; it returns a function that undoes it. With reduced motion there is no press. */
export function installPress(): () => void {
  let held: { id: number; x: number; y: number; press: () => void; touch: boolean } | undefined
  let letGo: (() => void) | undefined
  let stopWait = () => {}
  const drop = () => {
    stopWait()
    held = undefined
    letGo?.()
    letGo = undefined
  }
  const down = (event: PointerEvent) => {
    if (!event.isPrimary) return
    drop()
    if (event.button !== 0 || reducedMotion() || !(event.target instanceof Element)) return
    const hit = event.target.closest<HTMLElement>(PRESSABLE)
    if (!hit || hit.matches(OFF) || (hit.matches(FIELD) && !hit.matches(TICK))) return
    const { clientX: x, clientY: y, pointerId: id } = event
    const press = () => { letGo ??= pressIn(hit, x, y) }
    const touch = event.pointerType !== 'mouse'
    held = { id, x, y, press, touch }
    if (touch) stopWait = afterSilence(REST_MS, press)
    else press()
  }
  const move = (event: PointerEvent) => {
    if (held?.touch && event.pointerId === held.id && Math.hypot(event.clientX - held.x, event.clientY - held.y) >= SLOP) drop()
  }
  const up = (event: PointerEvent) => {
    if (event.pointerId !== held?.id) return
    held.press()
    drop()
  }
  const cancel = (event: PointerEvent) => { if (event.pointerId === held?.id) drop() }
  // In the capture phase: a component that stops the event keeps its press.
  const passive = { capture: true, passive: true }
  window.addEventListener('pointerdown', down, passive)
  window.addEventListener('pointermove', move, passive)
  window.addEventListener('pointerup', up, passive)
  window.addEventListener('pointercancel', cancel, passive)
  window.addEventListener('blur', drop)
  return () => {
    drop()
    window.removeEventListener('pointerdown', down, passive)
    window.removeEventListener('pointermove', move, passive)
    window.removeEventListener('pointerup', up, passive)
    window.removeEventListener('pointercancel', cancel, passive)
    window.removeEventListener('blur', drop)
  }
}
