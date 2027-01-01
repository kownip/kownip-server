import { PHONE_QUERY, TABLET_QUERY, goBack, reducedMotion } from '@kow/shared'
import { flushSync } from 'react-dom'
import type { NavigateFunction } from 'react-router'

/** The view-transition name the clicked card and the title page's hero share, so the card grows into the hero. */
export const TITLE_ART = 'title-art'

/** Which card a title was opened from: its shelf and id, because one title can sit in several shelves. */
export interface Origin { shelf: string; id: string }

/** What the opening card already shows of a title: the title page's skeleton uses it, so the sheet opens on the card's
    own poster and name instead of empty bars. `poster` only when the card's picture is on screen (in the cache). */
export interface Peek {
  id: string; title: string; year?: number; poster?: string
  /** Touch screens: the episode whose page opens over the title's (a Continue watching card), and its place ("S1 E4"). `poster` is then
      the episode's still. `resume`: where Play starts (ms), the share watched (0 to 1) and the time left, when the card knows them for sure. */
  episode?: string; place?: string; resume?: { at: number; share: number; left: string }
}

let opened: Origin | null = null
let peek: Peek | null = null
/** The peek of the last opened title, when it is title `id`. */
export const titlePeek = (id: string) => (peek?.id === id ? peek : undefined)
/** Forget the episode that the card asked for, once title `id` has read it. */
export function dropPeekEpisode(id: string) {
  if (peek?.id === id) peek = { ...peek, episode: undefined }
}
interface LeftEpisode { title: string; season: number; number: number }
let left: LeftEpisode | undefined
/** The episode whose page was just closed, for the swipe that goes forward again. `undefined` forgets it. */
export function leaveEpisode(episode: LeftEpisode | undefined) { left = episode }
export const leftEpisode = (title: string) => (left?.title === title ? left : undefined)
let focusOrigin: Origin | null = null
/** Phone only: the card a title was opened from, while Back shrinks the title's header into it. */
let shrinkTo: Origin | null = null
const phoneWidth = () => !!window.matchMedia?.(PHONE_QUERY).matches
/** A tablet: a title is a page that comes in from the right, and no card grows into it. */
const tablet = () => !!window.matchMedia?.(TABLET_QUERY).matches

/** Remember the source card before navigation away from Home. */
export function rememberCardFocus(origin: Origin) { focusOrigin = origin }
export function pendingCardShelf() { return focusOrigin?.shelf }

/** Consume the source card once Home has rendered it, including after browser Back. */
export function restoreCardFocus(shelf: string, id: string) {
  if (focusOrigin?.shelf !== shelf || focusOrigin.id !== id) return false
  focusOrigin = null
  return true
}

/** react-router's own `viewTransition` option is not available in a hash router, so these call the browser API.
    The router commits synchronously (`useTransitions={false}`) so the new page is in the DOM when the browser takes
    its "after" snapshot. Without the API they just navigate. */
const canMorph = () => 'startViewTransition' in document && !reducedMotion()
/** How long a click may wait for `ready` before the page opens as it is. */
const READY_MS = 600
const inTransition = (go: () => void, ready?: Promise<unknown>) => {
  const run = () => flushSync(go)
  if (!canMorph()) { run(); return undefined }
  // The browser keeps showing the old page until this promise settles, then snapshots the new one.
  return document.startViewTransition(ready ? () => settled(ready).then(run) : run)
}
const settled = (ready: Promise<unknown>) => Promise.race([ready, new Promise((r) => setTimeout(r, READY_MS))])
/** Counts the clicks on cards, so that a click that still waits for `ready` gives way to a later one. */
let clicks = 0

let heroFold: ReturnType<typeof inTransition>

function finishHeroFold() {
  heroFold = undefined
  document.documentElement.removeAttribute('data-title-folding')
}

/** Reflow the real page in one commit while the browser moves the hero and episode snapshots. */
export function toggleTitleHero(go: () => void, animate: boolean) {
  heroFold?.skipTransition()
  if (!animate || !canMorph()) { finishHeroFold(); go(); return }

  document.documentElement.setAttribute('data-title-folding', '')
  const transition = inTransition(go)
  heroFold = transition
  const finish = () => { if (heroFold === transition) finishHeroFold() }
  void transition?.finished.then(finish, finish)
}

/** Open a title from a card using either a picture morph or a page fade. On a wide screen `ready` holds navigation back
    (up to READY_MS) until the page's data and picture are in hand, so the transition arrives on the finished page. On a
    phone the title sheet opens at once on its skeleton and fills in when the data arrives: a tap must answer at once.
    Under reduced motion the page simply appears: the same wait, then no morph and no fade. */
export function openTitle(navigate: NavigateFunction, card: HTMLElement, to: string, origin: Origin, ready?: Promise<unknown>, mode: 'morph' | 'fade' = 'morph', seen?: Peek) {
  rememberCardFocus(origin)
  peek = seen ?? null
  left = undefined
  // On a tablet the page's own movement is the only one. So it is for a card of an episode: its picture is the episode's, not the title's.
  if (tablet() || (seen?.episode && phoneWidth())) {
    clicks++
    opened = null
    lastOpened = reducedMotion() || tablet() ? null : origin
    flushSync(() => navigate(to))
    return
  }
  const reduced = reducedMotion()
  opened = reduced || (mode === 'morph' && canMorph()) ? origin : null
  lastOpened = opened
  const art = card.querySelector<HTMLElement>('.hm-art')
  // Two elements with one name abort the whole transition, so clear any other card.
  document.querySelectorAll<HTMLElement>('.hm-art').forEach((el) => { if (el !== art) el.style.viewTransitionName = '' })
  if (art && canMorph()) art.style.viewTransitionName = mode === 'morph' ? TITLE_ART : ''
  // At phone width the page stays under the title sheet: the card gives the name up in the same update, so only the
  // sheet's picture holds it in the new state (two holders would cancel the transition).
  const phone = phoneWidth()
  const click = ++clicks
  if (reduced && ready && !phone) {
    const from = location.href
    // The page stays live while it waits, so the viewer may have gone somewhere else.
    const go = () => { if (click === clicks && location.href === from) navigate(to) }
    void settled(ready).then(go, go)
    return
  }
  const t = inTransition(() => { navigate(to); if (art && phone) art.style.viewTransitionName = '' }, phone ? undefined : ready)
  // Opening and going back style the pictures differently (see styles.css).
  if (t && mode === 'morph') {
    document.documentElement.setAttribute('data-opening', '')
    void t.finished.finally(() => document.documentElement.removeAttribute('data-opening'))
  }
}

/** Back from a title page (`goBack`: the app's previous page, else `to`): fade the whole page, including the hero, into the previous page. On a phone, a title opened
    from a card shrinks its header back into that card instead (the card takes the name again: `shrinkName`). */
export function closeTitle(navigate: NavigateFunction, to = '/') {
  if (heroFold) { heroFold.skipTransition(); finishHeroFold() }
  const leave = () => goBack(navigate, to)
  // The title slid out already (a swipe, or the Back of a page): there is nothing left to morph.
  if (document.querySelector('.td-sheet-page[data-closing]')) { lastOpened = null; opened = null; leave(); return }
  // The title sheet: the root is not photographed, so the page under the sheet takes taps while the sheet fades
  // (styles.css). A whole-page snapshot sends every tap to the root until the transition ends.
  const layer = document.querySelector<HTMLElement>('.drawer-layer:has(.td-sheet-page)')
  const sheet = layer ? keepPageLive() : undefined
  // Back (navigate(-1)) removes the sheet later, on popstate. The sheet must give up its name in the new state now:
  // a named element that leaves while the transition runs ends it at once.
  const change = layer ? () => { leave(); layer.style.viewTransitionName = 'none' } : leave
  if (phoneWidth() && lastOpened && canMorph() && document.querySelector('.td-ph-top')) {
    shrinkTo = lastOpened
    lastOpened = null
    opened = null
    const top = document.querySelector<HTMLElement>('.td-ph-top')!
    top.style.viewTransitionName = TITLE_ART
    document.documentElement.setAttribute('data-closing-title', '')
    // At phone width the page under the title sheet stays mounted: its card takes the name in the same update.
    const card = document.querySelector<HTMLElement>(`[data-card="${CSS.escape(`${shrinkTo.shelf}:${shrinkTo.id}`)}"] .hm-art`)
    const t = inTransition(() => { change(); if (card) { top.style.viewTransitionName = ''; card.style.viewTransitionName = TITLE_ART } })
    sheet?.(t)
    const done = () => { shrinkTo = null; document.documentElement.removeAttribute('data-closing-title'); document.querySelectorAll<HTMLElement>('.hm-art').forEach((el) => { if (el.style.viewTransitionName === TITLE_ART) el.style.viewTransitionName = '' }) }
    void t?.finished.then(done, done)
    if (!t) done()
    return
  }
  // Remove the hero's separate snapshot before the browser captures the outgoing page.
  document.querySelectorAll<HTMLElement>('.hero').forEach((hero) => {
    if (hero.style.viewTransitionName === TITLE_ART) hero.style.viewTransitionName = 'none'
  })
  opened = null
  const t = inTransition(change)
  sheet?.(t)
}

/** Marks the root as not photographed (`data-closing-sheet`) and returns a function that clears the mark when the given
    transition ends, or at once without one. */
function keepPageLive() {
  const root = document.documentElement
  root.setAttribute('data-closing-sheet', '')
  return (t: ReturnType<typeof inTransition>) => {
    const done = () => root.removeAttribute('data-closing-sheet')
    if (t) void t.finished.then(done, done)
    else done()
  }
}

/** The title page was reached by a card growing into it (or appears at once, under reduced motion): its hero must already be on screen when the browser takes
    the "after" snapshot (no fade-in from nothing). While the title loads it wears no picture: the card's poster
    would show as a giant crop of itself. */
export const arrivedByCard = () => opened !== null

let lastOpened: Origin | null = null

/** Phone, Back from a title: true for the card the title was opened from, which takes the shared name again so the
    title's header shrinks into it. Called by the card while it renders after Back. */
export const shrinkName = (shelf: string, id: string) => !!shrinkTo && shrinkTo.shelf === shelf && shrinkTo.id === id
