import { flushSync } from 'react-dom'
import type { NavigateFunction } from 'react-router'
import { reducedMotion } from '../motion/reducedMotion'
import { SPRING, glide } from '../motion/spring'
import { tokenMs } from '../motion/time'

/** A move within one area: the page fades out, then the router swaps it and the new page's own fade-in plays. No view
    transition, so the side rail (and its glide) is never frozen under a snapshot, and nothing is photographed.
    The fade holds the page at 0 until the move. Call the function it returns after the move: it removes the fade, and
    fades the page back in when the router kept the same element (a move to the same page with another query, such as
    Back from a detail sheet). Without this, the kept page would stay invisible. */
async function fadeOut(): Promise<() => void> {
  const page = document.querySelector<HTMLElement>('.canvas > .page')
  if (!page || typeof page.animate !== 'function') return () => undefined
  const duration = tokenMs('--dur-fast') || 150
  const easing = getComputedStyle(document.documentElement).getPropertyValue('--ease-soft').trim() || 'ease'
  const fade = page.animate({ opacity: [1, 0] }, { duration, easing, fill: 'forwards' })
  // A hidden tab does not tick animations, so never wait on one for longer than it should take.
  await Promise.race([fade.finished.catch(() => undefined), new Promise((resolve) => window.setTimeout(resolve, duration + 100))])
  return () => {
    fade.cancel?.()
    if (page.isConnected) page.animate({ opacity: [0, 1] }, { duration, easing })
  }
}

/** Calls `shown` once the browser has applied a history step (`navigate(-1)`), or after a second when nothing moved. */
function afterHistoryMove(shown: () => void) {
  let done = false
  const finish = () => {
    if (done) return
    done = true
    window.removeEventListener('hashchange', onMove)
    window.clearTimeout(timer)
    window.requestAnimationFrame(() => shown())
  }
  const onMove = () => finish()
  window.addEventListener('hashchange', onMove)
  const timer = window.setTimeout(finish, 1000)
}

/** While a view transition runs the live page sits under its snapshots and cannot be hovered or clicked. Rather than make
    people wait, end the transition (it jumps to its final state) when an input is pressed, so the page underneath is usable at once. */
function endOnInput(transition: ReturnType<Document['startViewTransition']>) {
  const stop = () => transition.skipTransition()
  const options = { capture: true, passive: true } as const
  for (const type of ['pointerdown', 'keydown', 'wheel'] as const) window.addEventListener(type, stop, options)
  void transition.finished.catch(() => undefined).finally(() => {
    for (const type of ['pointerdown', 'keydown', 'wheel'] as const) window.removeEventListener(type, stop, options)
  })
}

/** `cross` is a move within one area where the new page fades in as the old one fades out, both on screen together (the
    browser's own crossfade of the page; the side rail is not photographed). `fade` is out first, then in.

    Move between two pages that share the shell (header and side rail) by swiping the side rail: forward pushes it
    left, back pushes it right, while the page swipes in the same direction. The browser animates the
    side rail as a view transition, and `data-slide` on `<html>` picks the
    direction for the CSS in `Shell.css`. The router commits synchronously (`useTransitions={false}`) so the new page
    is in the DOM for the browser's "after" snapshot. Without view transitions it just navigates. Under
    reduced motion every direction is a fade. */
export async function slideTo(navigate: NavigateFunction, to: string | number, direction: 'forward' | 'back' | 'fade' | 'cross' = 'forward', preload?: () => Promise<unknown>) {
  // A lazy page must be loaded first, or the transition would capture its loading fallback.
  if (preload) await preload().catch(() => undefined)
  // A number steps through history, which the browser applies later: fade, since there is nothing to photograph.
  if (typeof to === 'number') { const shown = await fadeOut(); navigate(to); afterHistoryMove(shown); return }
  const go = () => flushSync(() => navigate(to))
  if (direction === 'fade' || reducedMotion()) { const shown = await fadeOut(); go(); shown(); return }
  if (!('startViewTransition' in document)) { go(); return }
  const root = document.documentElement
  root.dataset.slide = direction
  const transition = document.startViewTransition(go)
  endOnInput(transition)
  void transition.finished.finally(() => { delete root.dataset.slide })
}

/** How far the page of a tab travels as it arrives (px). */
const TAB_IN = 32
/** The page between the bars: the Shell's page, or the `main` of a page that has no Shell. */
const pageArea = () => document.querySelector<HTMLElement>('.canvas > .page') ?? document.querySelector<HTMLElement>('main')

/** Goes to another tab of a phone's bottom bar. The old page fades at once and the new one comes in from the side of its tab: `side` is 1 for
    a tab at the right of the current one, -1 for one at the left. It is no view transition: the bar stays live, so its glass goes
    to the new tab at the same time. Under reduced motion it is a fade. */
export async function switchTab(navigate: NavigateFunction, to: string, side: 1 | -1) {
  if (reducedMotion()) return slideTo(navigate, to, 'fade')
  const old = pageArea()
  const duration = tokenMs('--dur-instant') || 70
  const easing = getComputedStyle(document.documentElement).getPropertyValue('--ease-soft').trim() || 'ease'
  const out = typeof old?.animate === 'function'
    ? old.animate({ opacity: [1, 0] }, { duration, easing, fill: 'forwards' })
    : undefined
  await out?.finished.catch(() => undefined)
  flushSync(() => navigate(to))
  out?.cancel()
  const page = pageArea()
  if (page) glide(page, { from: [side * TAB_IN], spring: SPRING.travel, frame: ([x = 0]) => ({ translate: `${x}px`, opacity: 1 - Math.min(1, Math.abs(x) / TAB_IN) }) })
}

/** The phone account button opens More as a drawer that comes in from the right, and closes it back out. The whole screen is one snapshot (`data-reveal` names no parts), so this works on phone pages, which have no shell
    `.page`. `to` is a route (with the router `state` for it), or a history step such as -1. Without view transitions, or with reduced motion, it just navigates.
    `pressed` is the bar button that was tapped: the slide shows a picture of the bar, so the button springs back as a part of its own. */
export function revealFrom(navigate: NavigateFunction, to: string | number, mode: 'open' | 'close', state?: unknown, pressed?: Element | null) {
  const go = () => (typeof to === 'number' ? navigate(to) : flushSync(() => navigate(to, { state })))
  if (!('startViewTransition' in document) || reducedMotion()) { go(); return }
  const root = document.documentElement
  root.dataset.reveal = mode
  pressed?.setAttribute('data-reveal-press', '')
  const update = typeof to === 'number'
    // History applies later, on popstate, and the router may redraw inside its own popstate handler, before a listener
    // added here would run. Rendering is paused during this update (no animation frames). So watch the DOM from before
    // the move and count a change once the address has moved: a mutation callback runs after React's whole commit.
    ? () => new Promise<void>((resolve) => {
        const from = location.href
        const observer = new MutationObserver(() => { if (location.href !== from) finish() })
        const finish = () => { observer.disconnect(); window.clearTimeout(timer); resolve() }
        const timer = window.setTimeout(finish, 500)
        observer.observe(document.body, { childList: true, subtree: true })
        navigate(to)
      })
    : go
  const transition = document.startViewTransition(update)
  endOnInput(transition)
  void transition.finished.finally(() => {
    delete root.dataset.reveal
    pressed?.removeAttribute('data-reveal-press')
  })
}

type Area = 'preferences' | 'admin'
const areaOf = (hash: string): Area | undefined => (/^#\/admin(\/|$)/.test(hash) ? 'admin' : /^#\/preferences(\/|$)/.test(hash) ? 'preferences' : undefined)

/** The browser's own back and forward (Alt+Arrow, a mouse button, a swipe) change the route without going through
    `slideTo`, and the router repaints at once, leaving nothing to animate from. This catches the `popstate` first, holds it
    back, and replays it inside a view transition: preferences to admin swipes, a move within one area fades.
    Call it once at start-up, before the router mounts, so this listener runs first. Other routes are left alone. */
export function animateHistory(preload?: (hash: string) => Promise<unknown> | undefined) {
  let from = location.hash
  let replaying = false
  for (const method of ['pushState', 'replaceState'] as const) {
    const original = history[method].bind(history)
    history[method] = (...args: Parameters<History['pushState']>) => {
      original(...args)
      from = location.hash
    }
  }
  window.addEventListener('popstate', (event) => {
    const before = from
    from = location.hash
    if (replaying) return
    const a = areaOf(before)
    const b = areaOf(location.hash)
    if (!a || !b || !('startViewTransition' in document)) return
    event.stopImmediatePropagation()
    const target = location.hash
    const direction = 'fade' as const
    void (async () => {
      await preload?.(target)?.catch(() => undefined)
      const replay = () => {
        replaying = true
        try { flushSync(() => window.dispatchEvent(new PopStateEvent('popstate', { state: history.state }))) } finally { replaying = false }
      }
      if (direction === 'fade') { const shown = await fadeOut(); replay(); shown(); return }
      const root = document.documentElement
      root.dataset.slide = direction
      const transition = document.startViewTransition(replay)
      endOnInput(transition)
      void transition.finished.finally(() => { delete root.dataset.slide })
    })()
  }, { capture: true })
}
