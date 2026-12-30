import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { flushSync } from 'react-dom'
import { RAIL_BAR_QUERY, SPRING, glide, glideAt, scrollAtEdge, scrollerOf, stopGlide, swallowNextClick } from '@kow/shared'
import { widgetDef, type WidgetSize } from './catalog'
import { arrange, makeRoom, snapSize, spanOf, type Cell, type Shown, type Span } from './layout'

/** How long a widget must stay over a place before the others make room for it (ms). Without this pause they jump about
    while it only passes over them. */
export const PAUSE_MS = 110
/** Press and hold: outside edit mode, where it also opens edit mode, and in it, where a shorter hold tells a drag from a
    scroll (ms). And how far a finger may move before the press is a scroll (px). */
const HOLD_MS = 450
const HOLD_EDIT_MS = 180
const HOLD_SLOP = 8
/** The speed of a release counts over this long (ms), and up to this much (px per second). */
const FLICK_MS = 80
const FLICK_MAX = 1800
/** A widget farther from the held one starts a little later (ms per cell, and the most). */
const LATER_MS = 14
const LATER_MAX = 56

const px = (value: string) => Number.parseFloat(value) || 0
/** The zoom the page is drawn with: a very wide window enlarges the portal (Shell.css). The pointer and
    `getBoundingClientRect` count in pixels of the window; `offsetLeft`, the rows of the grid and `translate` count in
    pixels of the page, so a distance of the first kind is divided by this before it meets the second. */
const zoomOf = (el: HTMLElement) => el.currentCSSZoom ?? 1

/** The columns of the grid, and the distance from one cell to the next, in pixels of the page. */
function gridOf(box: HTMLElement) {
  const css = getComputedStyle(box)
  const columns = css.gridTemplateColumns.split(' ').filter(Boolean).length
  const gap = px(css.columnGap)
  return { columns, gap, stepX: (box.getBoundingClientRect().width / zoomOf(box) + gap) / columns, stepY: px(css.gridAutoRows) + px(css.rowGap) }
}

const cellsOf = (box: HTMLElement) => [...box.querySelectorAll<HTMLElement>(':scope > [data-key]')]
const cellOf = (box: HTMLElement, key: string) => box.querySelector<HTMLElement>(`:scope > [data-key="${key}"]`)
/** The part of a cell that is picked up. The cell itself stays in the grid, as the place it would land in. */
const liftOf = (cell: HTMLElement) => cell.querySelector<HTMLElement>('.dash-lift')!
const coverOf = (cell: HTMLElement) => cell.querySelector<HTMLElement>('.dash-edit-cover')
const bodyOf = (cell: HTMLElement) => cell.querySelector<HTMLElement>('.dash-cell-body')!

const move = ([x = 0, y = 0]: number[]): Keyframe => ({ translate: `${x}px ${y}px` })

interface Press {
  key: string
  mode: 'move' | 'size'
  id: number
  /** The pointer, in pixels of the window. */
  x: number
  y: number
  /** From the corner of the widget that the press holds on to, to the pointer: the top left corner of one that moves, the
      dragged corner of one that changes its size. Pixels of the window. */
  grabX: number
  grabY: number
  held: boolean
  timer: number
  /** The places of the pointer in the last moments, for the speed of the release. */
  path: { x: number; y: number; at: number }[]
  /** The cell of a widget that changes its size, as it was. */
  from?: Cell
}

/** What the grid shows while a widget is held. */
export interface Drag {
  key: string
  mode: 'move' | 'size'
  order: string[]
  size: WidgetSize
  /** The handle is at the bottom left: the widget ends at the right edge, so it can only grow to the left. */
  mirrored: boolean
}

interface Place { x: number; y: number; w: number; h: number }

/** Moving and sizing the widgets of the grid, as on a phone's home screen. A widget is picked up and follows the pointer;
    its cell stays in the grid as the place it would land in. When it rests over a place, the others make room on a spring,
    each from where it is and as fast as it moves. Every change is reported once, at the drop.

    While a widget is held the DOM keeps its order, and the CSS `order` moves the cells. A widget that moves for any reason
    (a drop, a key, a new size) travels the same way. */
export function useWidgetDrag(grid: RefObject<HTMLElement | null>, items: readonly Shown[], { editing, onHold, onMove, onSize }: {
  editing: boolean
  /** Press and hold outside edit mode: opens edit mode. The same press then holds the widget. */
  onHold: () => void
  onMove: (key: string, order: string[]) => void
  onSize: (key: string, size: WidgetSize, order: string[]) => void
}) {
  const [drag, setDrag] = useState<Drag | null>(null)
  const press = useRef<Press | null>(null)
  /** What the held widget asks for now, and since when. The page shows it after the pause. */
  const wanted = useRef<{ drag: Drag; timer: number } | null>(null)
  const places = useRef<{ width: number; at: Map<string, Place> }>({ width: 0, at: new Map() })
  const shown = drag === null ? items : items.map((w) => (w.key === drag.key ? { ...w, size: drag.size } : w))
  const order = drag?.order ?? items.map((w) => w.key)

  /** Keeps what is held under the pointer, wherever the grid puts its cell. */
  const follow = () => {
    const p = press.current
    const box = grid.current
    const cell = p?.held && box ? cellOf(box, p.key) : null
    if (!p || !box || !cell) return
    const r = box.getBoundingClientRect()
    const zoom = zoomOf(box)
    const x = (p.x - p.grabX - r.left) / zoom
    const y = (p.y - p.grabY - r.top) / zoom
    if (p.mode === 'move') {
      liftOf(cell).style.translate = `${x - cell.offsetLeft}px ${y - cell.offsetTop}px`
      return
    }
    const cover = coverOf(cell)
    if (!cover) return
    const { size } = wantedSize(box, p, x, y)
    const mirrored = cover.closest('[data-mirrored]') !== null
    cover.style.inlineSize = `${size.w}px`
    cover.style.blockSize = `${size.h}px`
    cover.style.insetInlineStart = mirrored ? `${cell.offsetWidth - size.w}px` : '0'
  }

  /** The size that a pointer at `x`, `y` (pixels of the page, from the grid) asks for: in pixels for the outline, which
      stops a little outside the sizes the widget has, and in cells. */
  const wantedSize = (box: HTMLElement, p: Press, x: number, y: number) => {
    const { columns, gap, stepX, stepY } = gridOf(box)
    const widget = items.find((w) => w.key === p.key)!
    const from = p.from!
    const mirrored = isMirrored(from, columns)
    const spans = widgetDef(widget.id).sizes.map((size) => spanOf({ id: widget.id, size }, columns))
    const near = (value: number, all: number[]) => Math.max(Math.min(...all) - 0.15, Math.min(Math.max(...all) + 0.15, value))
    const w = near(((mirrored ? (from.x + from.w) * stepX - gap - x : x - from.x * stepX) + gap) / stepX, spans.map((s) => s.w))
    const h = near((y - from.y * stepY + gap) / stepY, spans.map((s) => s.h))
    return { cells: { w, h }, size: { w: w * stepX - gap, h: h * stepY - gap }, mirrored, columns }
  }

  // After every change of the order or a size: each widget travels from where it is to its new place. Not after a change of
  // the width, which moves everything.
  const shape = `${order.join()}|${shown.map((w) => `${w.key}:${w.size}`).join()}`
  useLayoutEffect(() => {
    const box = grid.current
    if (!box) return
    const was = places.current
    const now = { width: box.clientWidth, at: new Map<string, Place>() }
    const cells = cellsOf(box)
    for (const el of cells) now.at.set(el.dataset.key!, { x: el.offsetLeft, y: el.offsetTop, w: el.offsetWidth, h: el.offsetHeight })
    const same = was.width === now.width
    const p = press.current
    const centre = p ? now.at.get(p.key) : undefined
    const { stepX } = gridOf(box)
    for (const el of cells) {
      const key = el.dataset.key!
      const from = was.at.get(key)
      const to = now.at.get(key)!
      if (!from || !same) continue
      const mine = p?.held === true && p.key === key
      // A held widget is where the pointer is, not where its cell is.
      if (!(mine && p.mode === 'move')) {
        const mirrored = mine && el.dataset.mirrored !== undefined
        const dx = mirrored ? from.x + from.w - to.x - to.w : from.x - to.x
        const dy = from.y - to.y
        if (dx !== 0 || dy !== 0) {
          const { from: at, speed } = glideAt(el)
          const rests = at.every((v) => v === 0)
          const far = centre ? Math.hypot(to.x - centre.x, to.y - centre.y) / stepX : 0
          glide(el, { from: [at[0]! + dx, at[1]! + dy], speed, spring: SPRING.travel, frame: move, delay: rests ? Math.min(LATER_MAX, far * LATER_MS) : 0 })
        }
      }
      const grow = [to.w - from.w, to.h - from.h]
      if (grow[0] === 0 && grow[1] === 0) continue
      const mirrored = el.dataset.mirrored !== undefined
      // The content is laid out for the new size at once and is uncovered, so its text is never stretched.
      glide(bodyOf(el), {
        from: grow.map((d) => Math.max(0, d)), spring: SPRING.travel,
        frame: ([x = 0, y = 0]) => ({ clipPath: `inset(0px ${mirrored ? 0 : Math.max(0, x)}px ${Math.max(0, y)}px ${mirrored ? Math.max(0, x) : 0}px round var(--radius-panel))` }),
      })
      const cover = coverOf(el)
      if (cover && !mine) settleCover(cover, [-grow[0]!, -grow[1]!], [0, 0], mirrored)
    }
    places.current = now
    follow()
  }, [shape, grid]) // eslint-disable-line react-hooks/exhaustive-deps -- `follow` only reads refs

  /** Shows what the held widget asks for. */
  const show = useEffectEvent(() => {
    const next = wanted.current
    if (!next || !press.current?.held) return
    window.clearTimeout(next.timer)
    wanted.current = null
    setDrag(next.drag)
  })

  /** Works out what the held widget asks for where it is now. */
  const aim = useEffectEvent(() => {
    const p = press.current
    const box = grid.current
    const widget = items.find((w) => w.key === p?.key)
    if (!p?.held || !box || !drag || !widget) return
    const { columns, stepX, stepY } = gridOf(box)
    if (stepX <= 0 || stepY <= 0) return
    const r = box.getBoundingClientRect()
    const zoom = zoomOf(box)
    const x = (p.x - p.grabX - r.left) / zoom
    const y = (p.y - p.grabY - r.top) / zoom
    const list = items.map((w) => w.key)
    const spans = new Map<string, Span>(items.map((w) => [w.key, spanOf(w, columns)]))
    let size = drag.size
    let span = spans.get(p.key)!
    let held = { x: x / stepX + span.w / 2, y: y / stepY + span.h / 2 }
    if (p.mode === 'size') {
      const want = wantedSize(box, p, x, y)
      size = snapSize(widget.id, columns, want.cells, wanted.current?.drag.size ?? drag.size)
      span = spanOf({ id: widget.id, size }, columns)
      const from = p.from!
      held = { x: want.mirrored ? from.x + from.w - span.w / 2 : from.x + span.w / 2, y: from.y + span.h / 2 }
    }
    const pending = wanted.current?.drag ?? drag
    // A widget can come or go while one is held (the server turns downloads off): then the order on screen does not count.
    const now = pending.order.length === list.length && pending.order.every((key) => spans.has(key)) ? pending.order : list
    const next = p.mode === 'size' && size === widget.size ? list : makeRoom(list, spans, columns, p.key, span, held, now)
    if (size === pending.size && next.join() === pending.order.join()) return
    window.clearTimeout(wanted.current?.timer)
    wanted.current = null
    if (size === drag.size && next.join() === drag.order.join()) return
    // A size snaps at once: the person sees what the corner does. A place waits until the widget rests over it.
    if (p.mode === 'size' && size !== drag.size) setDrag({ ...drag, size, order: next })
    else wanted.current = { drag: { ...drag, size, order: next }, timer: window.setTimeout(() => show(), PAUSE_MS) }
  })

  /** The press becomes a hold: the widget is picked up, or its corner is. */
  const pickUp = useEffectEvent(() => {
    const p = press.current
    const box = grid.current
    if (!p || !box) return
    window.clearTimeout(p.timer)
    if (!editing) {
      // The bar of edit mode comes in over the grid; the widgets stay under the finger.
      const top = box.getBoundingClientRect().top
      flushSync(onHold)
      scrollerOf(box).scrollBy({ top: box.getBoundingClientRect().top - top, behavior: 'instant' })
    }
    const cell = cellOf(box, p.key)
    const widget = items.find((w) => w.key === p.key)
    if (!cell || !widget) return
    box.setPointerCapture?.(p.id)
    const { columns } = gridOf(box)
    const list = items.map((w) => w.key)
    p.from = arrange(list, new Map(items.map((w) => [w.key, spanOf(w, columns)])), columns).get(p.key)!
    const mirrored = p.mode === 'size' && isMirrored(p.from, columns)
    const lift = liftOf(cell)
    const r = lift.getBoundingClientRect()
    const zoom = zoomOf(box)
    if (p.mode === 'move') {
      p.grabX = p.x - r.left
      p.grabY = p.y - r.top
      // It grows a little around the finger, not around its middle.
      lift.style.transformOrigin = `${p.grabX / zoom}px ${p.grabY / zoom}px`
    } else {
      p.grabX = p.x - (mirrored ? r.left : r.right)
      p.grabY = p.y - r.bottom
    }
    // It is picked up where it is, also on its way to a place.
    stopGlide(cell)
    stopGlide(lift)
    p.held = true
    cell.removeAttribute('data-settling')
    flushSync(() => setDrag({ key: p.key, mode: p.mode, order: list, size: widget.size, mirrored }))
    follow()
  })

  const release = useEffectEvent((drop: boolean) => {
    const p = press.current
    if (!p) return
    press.current = null
    window.clearTimeout(p.timer)
    const want = wanted.current?.drag ?? drag
    window.clearTimeout(wanted.current?.timer)
    wanted.current = null
    const box = grid.current
    const cell = box && cellOf(box, p.key)
    const widget = items.find((w) => w.key === p.key)
    if (!p.held || !box || !cell || !want || !widget) return
    swallowNextClick(box)
    const lift = liftOf(cell)
    const cover = coverOf(cell)
    const before = (p.mode === 'move' ? lift : cover ?? lift).getBoundingClientRect()
    const moved = want.order.join() !== items.map((w) => w.key).join()
    flushSync(() => {
      setDrag(null)
      if (!drop) return
      if (want.size !== widget.size) onSize(p.key, want.size, want.order)
      else if (moved) onMove(p.key, want.order)
    })
    lift.style.translate = ''
    if (cover) cover.style.inlineSize = cover.style.blockSize = cover.style.insetInlineStart = ''
    const zoom = zoomOf(box)
    const after = (p.mode === 'move' ? lift : cover ?? lift).getBoundingClientRect()
    if (p.mode === 'size') {
      if (cover) settleCover(cover, [(before.width - after.width) / zoom, (before.height - after.height) / zoom], [0, 0], want.mirrored)
      return
    }
    // From where it was let go, as fast as it was thrown. `before` is the enlarged box: compare the grabbed points.
    const share = { x: p.grabX / (after.width || 1), y: p.grabY / (after.height || 1) }
    const from = [(before.left + before.width * share.x - after.left - p.grabX) / zoom, (before.top + before.height * share.y - after.top - p.grabY) / zoom]
    const landing = glide(lift, { from, speed: drop ? flick(p, zoom) : [0, 0], spring: SPRING.settle, frame: move })
    if (!landing) return
    // It stays over the others until it lands.
    cell.setAttribute('data-settling', '')
    const end = () => cell.removeAttribute('data-settling')
    landing.addEventListener('finish', end)
    landing.addEventListener('cancel', end)
  })

  /** A press on a widget, on its grip or on its corner. */
  const pressed = useEffectEvent((event: PointerEvent) => {
    const target = event.target as HTMLElement
    const cell = target.closest<HTMLElement>('[data-key]')
    if (press.current?.held || !cell || event.button !== 0 || !event.isPrimary) return
    const corner = target.closest('.dash-edit-corner')
    const grip = target.closest('.dash-edit-grip')
    // The other buttons of a widget are buttons.
    if (!corner && !grip && target.closest('.dash-edit-tools')) return
    const mouse = event.pointerType === 'mouse'
    if (!editing && ((mouse && !window.matchMedia?.(RAIL_BAR_QUERY).matches) || document.querySelector('[role="menu"]'))) return
    window.clearTimeout(press.current?.timer)
    const now = !!corner || !!grip || (mouse && editing)
    press.current = {
      key: cell.dataset.key!, mode: corner ? 'size' : 'move', id: event.pointerId, x: event.clientX, y: event.clientY, grabX: 0, grabY: 0, held: false, path: [],
      timer: now ? 0 : window.setTimeout(() => {
        navigator.vibrate?.(10)
        pickUp()
      }, editing ? HOLD_EDIT_MS : HOLD_MS),
    }
    if (now) pickUp()
  })

  // The pointer is followed on the window, so nothing that React changes under it ends the press.
  useEffect(() => {
    const mine = (event: PointerEvent) => (press.current?.id === event.pointerId ? press.current : undefined)
    const onPointerMove = (event: PointerEvent) => {
      const p = mine(event)
      if (!p) return
      if (!p.held) {
        // It moved before the hold was long enough: it is a scroll.
        if (Math.hypot(event.clientX - p.x, event.clientY - p.y) > HOLD_SLOP) release(false)
        return
      }
      p.x = event.clientX
      p.y = event.clientY
      p.path = [...p.path.filter((s) => event.timeStamp - s.at < FLICK_MS), { x: p.x, y: p.y, at: event.timeStamp }]
      follow()
    }
    const onPointerUp = (event: PointerEvent) => {
      const p = mine(event)
      if (!p) return
      if (p.held) aim()
      p.path = p.path.filter((s) => event.timeStamp - s.at < FLICK_MS)
      release(true)
    }
    const onPointerCancel = (event: PointerEvent) => { if (mine(event)) release(false) }
    window.addEventListener('pointermove', onPointerMove)
    window.addEventListener('pointerup', onPointerUp)
    window.addEventListener('pointercancel', onPointerCancel)
    // A held widget does not scroll the page. This has to be there before the finger is down, and it cannot be passive.
    const box = grid.current
    const onPointerDown = (event: PointerEvent) => pressed(event)
    box?.addEventListener('pointerdown', onPointerDown)
    const onTouchMove = (event: TouchEvent) => { if (press.current?.held && event.cancelable) event.preventDefault() }
    // The long press of the browser itself: its menu.
    const onContextMenu = (event: Event) => { if (press.current) event.preventDefault() }
    box?.addEventListener('touchmove', onTouchMove, { passive: false })
    box?.addEventListener('contextmenu', onContextMenu)
    return () => {
      window.removeEventListener('pointermove', onPointerMove)
      window.removeEventListener('pointerup', onPointerUp)
      window.removeEventListener('pointercancel', onPointerCancel)
      box?.removeEventListener('pointerdown', onPointerDown)
      box?.removeEventListener('touchmove', onTouchMove)
      box?.removeEventListener('contextmenu', onContextMenu)
      window.clearTimeout(press.current?.timer)
      window.clearTimeout(wanted.current?.timer)
      press.current = null
      wanted.current = null
    }
  }, [grid]) // eslint-disable-line react-hooks/exhaustive-deps -- `follow` only reads refs

  /** Near the top or the bottom of the page a held widget scrolls it. */
  const scroll = useEffectEvent(() => {
    const p = press.current
    const box = grid.current
    if (!p?.held || !box) return
    if (scrollAtEdge(scrollerOf(box), p.y)) follow()
  })
  const dragging = drag !== null
  useEffect(() => {
    if (!dragging) return
    let frame = 0
    // Once a frame, however often the pointer reports.
    const tick = () => {
      scroll()
      aim()
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    // Escape puts the widget back. It ends only the drag, not edit mode.
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      release(false)
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('keydown', onKeyDown, true)
    }
  }, [dragging])

  return { drag, shown, order }
}

/** A widget that ends at the right edge and does not fill the row is sized by its bottom left corner. */
export const isMirrored = (cell: Cell, columns: number) => cell.x > 0 && cell.x + cell.w === columns

/** The speed of the release, in pixels of the page per second. */
function flick({ path }: Press, zoom: number): [number, number] {
  const first = path[0]
  const last = path.at(-1)
  if (!first || !last || last.at - first.at < 8) return [0, 0]
  const x = ((last.x - first.x) / (last.at - first.at)) * 1000 / zoom
  const y = ((last.y - first.y) / (last.at - first.at)) * 1000 / zoom
  const share = Math.min(1, FLICK_MAX / Math.hypot(x, y))
  return [x * share, y * share]
}

/** Lets the outline of a widget settle to its cells. The outline is one empty box in a cell of its own, so its new size
    lays out nothing else. */
function settleCover(cover: HTMLElement, from: [number, number], speed: [number, number], mirrored: boolean) {
  glide(cover, {
    from, speed, spring: SPRING.settle,
    frame: ([w = 0, h = 0]) => ({ inlineSize: `calc(100% + ${w}px)`, blockSize: `calc(100% + ${h}px)`, insetInlineStart: mirrored ? `${-w}px` : '0px' }),
  })
}
