import { flushSync } from 'react-dom'
import { UNSAFE_createHashHistory as createHashHistory } from 'react-router'

/** Back closes the top layer (a dialog, a sheet, a panel; on a touch screen also a menu) and not the page under it.
 *
 *  Each open layer has a history entry of its own on top of its page's: the same address, and `kowLayer`, its number from
 *  1 up, in `history.state`. Back leaves that entry, so the page and its address stay, and the layer is asked to close, as
 *  Escape asks. A layer that stays (it asks about unsaved changes) gets a new entry. A layer that closes by itself takes its entry
 *  with it. The router never hears of these steps.
 *
 *  - A new page opened from a layer takes the place of the layer's entry, so Back from it goes to the page under the layer.
 *  - A `replace` while a layer is open (a filter, a tab), or a `replaceAddress`, also reaches the page's entry, once the browser is
 *    back on it.
 *  - An entry whose layer is gone (Forward, a reload) is stepped over at once.
 *  - `idx`, the router's number for an entry, counts these entries too, so a difference of two is a number of steps.
 *    Use `pageIndex` for the page's own.
 *
 *  A layer that has an address of its own (the title sheet) has an entry already, and does not register. */

interface EntryState { usr?: unknown; key?: string; idx?: number | null; kowLayer?: number }
interface Layer { element: () => Element | null; close: () => void }
type RouterHistory = ReturnType<typeof createHashHistory>

const layers = new Set<Layer>()
/** Off until the app's router is made: a page without it (a test) has no entries to keep. */
let on = false
/** The keys of the page that the open layers lie over: a replaced page has a new one. */
let pageKeys = new Set<string>()
/** What a `replace` put on a layer's entry, for the entries under it. */
let carried: { state: EntryState; url: string } | null = null
/** A step of our own is under way. The router's next steps wait in `waiting` until it is done. */
let stepping = false
let waiting: (() => void)[] = []
/** The router was asked to go back: the layers that close on the way must not take a step too. */
let leaving = false
let planned = false
let pushing = false
/** Whether the move that the browser reports as a `replace` right now opens a new page: from a layer it takes the layer's entry. */
export const opensPage = () => pushing

/** The page of the address, without its query. */
const path = () => window.location.hash.split('?')[0]
const entry = () => (window.history.state ?? {}) as EntryState
const depth = () => entry().kowLayer ?? 0
/** The router's number of the page on screen, without the entries of the layers over it. */
export const pageIndex = (): number | undefined => { const { idx } = entry(); return typeof idx === 'number' ? idx - depth() : undefined }

/** Layers that still need an entry, the top one last. One that slides out is as good as closed. */
const open = () => [...layers]
  .filter(({ element }) => !element()?.querySelector(':scope > [data-closing]'))
  .sort((a, b) => {
    const x = a.element()
    const y = b.element()
    return x && y && y.compareDocumentPosition(x) & Node.DOCUMENT_POSITION_FOLLOWING ? 1 : -1
  })

function step(by: number) {
  stepping = true
  window.history.go(by)
}

/** Another page is on the screen. The browser makes entries of its own (an address typed over the app's): they get a key too.
 *  `idx` stays null there, as the router reads an entry with no state: without it the next page's number is NaN. */
function onPage() {
  const state = entry()
  const key = state.key ?? Math.random().toString(36).slice(2, 10)
  if (!state.key) window.history.replaceState({ ...state, idx: state.idx ?? null, key } satisfies EntryState, '')
  pageKeys = new Set([key])
  carried = null
}

/** Brings the entries in line with the open layers. */
function settle() {
  planned = false
  if (!on || stepping || leaving) return
  const have = depth()
  const want = open().length
  if (have > want) return step(want - have)
  for (let n = have + 1; n <= want; n++) {
    const state = entry()
    window.history.pushState({ ...state, idx: (state.idx ?? 0) + 1, kowLayer: n } satisfies EntryState, '')
  }
}
/** After React's own work for this event, so that layers that take each other's place count as one. */
function plan() {
  if (!on || planned) return
  planned = true
  queueMicrotask(settle)
}

/** Changes the address of the page on screen, without the router. An open layer lies on an entry of its own, so the page's entry
 *  gets the address when the layer goes. */
export function replaceAddress(url: string) {
  const state = entry()
  window.history.replaceState(state, '', url)
  if (state.kowLayer) carried = { state, url: window.location.href }
}

/** Gives a layer its history entry while it is open. Returns how to take it back. */
export function addLayer(layer: Layer): () => void {
  layers.add(layer)
  leaving = false
  plan()
  return () => { layers.delete(layer); plan() }
}

// At load, and in the capture phase: before `animateHistory` (slide.ts) and the router, which must not see these steps.
if (typeof window !== 'undefined') window.addEventListener('popstate', (event) => {
  // `animateHistory` plays an event again once the old page has faded: this has seen it.
  if (!on || !event.isTrusted) return
  const ours = stepping
  stepping = false
  leaving = false
  const to = entry()
  if (to.key && pageKeys.has(to.key)) {
    event.stopImmediatePropagation()
    if (carried) {
      const { idx, kowLayer } = to
      window.history.replaceState({ ...carried.state, idx, kowLayer }, '', carried.url)
      if (!kowLayer) carried = null
    }
    if (!ours) {
      const over = open()
      // At once, so that a second Back finds this layer gone.
      if (depth() < over.length) flushSync(() => over.at(-1)!.close())
    }
    plan()
  } else if (to.kowLayer) {
    // The entry of a layer that is gone, over another page.
    event.stopImmediatePropagation()
    step(-to.kowLayer)
  } else onPage()
  const next = waiting
  waiting = []
  next.forEach((go) => go())
}, { capture: true })

/** The hash router's history, for `unstable_HistoryRouter`, with the entries of the open layers kept out of its sight. */
export function createLayerHistory(): RouterHistory {
  const base = createHashHistory({ v5Compat: true })
  on = true
  onPage()
  plan()
  /** Once a step of ours is done: a step runs later, from wherever the browser is then. */
  const whenStill = (go: () => void) => { if (stepping) waiting.push(go); else go() }
  return Object.assign(Object.create(base) as RouterHistory, {
    push: (...args: Parameters<RouterHistory['push']>) => whenStill(() => {
      leaving = false
      const { key } = entry()
      if (depth()) { pushing = true; try { base.replace(...args) } finally { pushing = false } }
      else base.push(...args)
      // The layers of the page before are still open here: each takes its place in the count when it goes.
      if (entry().key !== key) onPage()
    }),
    replace: (...args: Parameters<RouterHistory['replace']>) => whenStill(() => {
      leaving = false
      const before = { state: entry(), path: path() }
      const { key, kowLayer } = before.state
      base.replace(...args)
      // Unchanged when a guard refused the move.
      if (entry().key === key) return
      if (!kowLayer) return onPage()
      // The same page with another query keeps what others noted on its entry (`RouteScroll`: where it is scrolled to).
      const now = path() === before.path ? { ...before.state, ...entry() } : entry()
      window.history.replaceState({ ...now, kowLayer } satisfies EntryState, '')
      pageKeys.add(now.key!)
      carried = { state: now, url: window.location.href }
    }),
    go: (by: number) => whenStill(() => {
      leaving = by < 0 && depth() > 0
      base.go(by < 0 ? by - depth() : by)
    }),
  })
}
