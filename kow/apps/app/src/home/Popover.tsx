import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { growFrom, useMenuEntry, usePop } from '@kow/shared'

interface PopoverProps {
  /** Renders the trigger; call `toggle` from its click. */
  trigger: (o: { toggle: () => void; open: boolean }) => ReactNode
  /** The panel content; `close` shuts the popover. */
  children: (close: () => void) => ReactNode
  /** Which edge of the trigger the panel lines up with. */
  align?: 'start' | 'end'
  /** Where the panel goes: under the trigger, floating over the page (`screen`: centred near the top of the
      viewport, outside the header, so the panel can be dragged about with `panelStyle`), or beside the trigger in front of the
      page and kept inside the window (`float`: for a trigger in a box that cuts what leaves it). Both floating panels are dialogs
      and need a `label`. A `float` panel takes the focus, and gives it back to the trigger on Escape. */
  anchor?: 'trigger' | 'screen' | 'float'
  /** The name of a `screen` or `float` panel. */
  label?: string
  /** Extra style for the panel, e.g. the custom properties that move a `screen` panel. */
  panelStyle?: CSSProperties
  /** Close when keyboard focus leaves the trigger and panel. */
  keyboardNavigation?: boolean
  /** Control whether the panel is open from outside (e.g. a keyboard shortcut). Leave unset and it keeps its own state. */
  open?: boolean
  onOpenChange?: (open: boolean) => void
}

/** The least distance (px) of a floating panel from its trigger and from the window's edges. */
const FLOAT_GAP = 8

/** Puts a floating panel under its trigger, else above it, else (a window with room for neither) at its side, and inside the
    window. It takes the zoom of the trigger, as a menu does (`Menu`): its box is in screen pixels, its offsets are in its own
    zoomed ones. */
function floatBeside(panel: HTMLElement, wrap: HTMLElement) {
  const zoom = wrap.currentCSSZoom ?? 1
  panel.style.zoom = String(zoom)
  const at = wrap.getBoundingClientRect()
  // Not its box on the screen: that one is smaller while the panel grows.
  const width = panel.offsetWidth * zoom
  const height = panel.offsetHeight * zoom
  const inside = (start: number, size: number, window: number) => Math.max(FLOAT_GAP, Math.min(start, window - size - FLOAT_GAP))
  const right = document.documentElement.clientWidth || window.innerWidth
  const below = at.bottom + FLOAT_GAP
  const above = at.top - FLOAT_GAP - height
  const fitsBelow = below + height <= window.innerHeight - FLOAT_GAP
  const fitsAbove = above >= FLOAT_GAP
  const top = inside(!fitsBelow && fitsAbove ? above : below, height, window.innerHeight)
  const side = at.right + FLOAT_GAP + width <= right - FLOAT_GAP ? at.right + FLOAT_GAP : at.left - FLOAT_GAP - width
  const left = inside(fitsBelow || fitsAbove ? at.left : side, width, right)
  panel.style.left = `${left / zoom}px`
  panel.style.top = `${top / zoom}px`
  const glass = panel.firstElementChild
  if (glass instanceof HTMLElement) growFrom(glass, wrap, { left, top }, zoom)
}

/** A trigger and the panel under it. It closes on a click outside or Escape; the panel is whatever
    the skin's Pane is, passed in as children. */
export function Popover({ trigger, children, align = 'start', anchor = 'trigger', label, panelStyle, keyboardNavigation, open: controlled, onOpenChange }: PopoverProps) {
  const [own, setOwn] = useState(false)
  const open = controlled ?? own
  const floats = anchor === 'float'
  const setOpen = (next: boolean) => { setOwn(next); onOpenChange?.(next) }
  const dismiss = useEffectEvent(() => setOpen(false)) // for the effects below, which must not re-subscribe on every render
  const wrap = useRef<HTMLDivElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  // A floating panel grows out of its trigger and goes back to it: its glass has the class `kow-pop`.
  const { present } = usePop(open && floats, () => panel.current?.firstElementChild)

  const leave = () => {
    setOpen(false)
    if (floats) wrap.current?.querySelector('button')?.focus()
  }
  useMenuEntry(open, () => panel.current, leave)
  const escape = useEffectEvent(leave)

  useLayoutEffect(() => {
    const el = panel.current
    const from = wrap.current
    if (!open || !floats || !el || !from) return
    const place = () => floatBeside(el, from)
    place()
    el.focus({ preventScroll: true })
    window.addEventListener('resize', place)
    window.addEventListener('scroll', place, true)
    return () => { window.removeEventListener('resize', place); window.removeEventListener('scroll', place, true) }
  }, [open, floats])

  useEffect(() => {
    if (!open) return
    const away = (e: PointerEvent) => { const at = e.target as Element; if (!wrap.current?.contains(at) && !panel.current?.contains(at) && !at.closest?.('[data-spotlight], [role="menu"]')) dismiss() } // a spotlight over the panel, or a menu opened from it, is part of it
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') escape() }
    document.addEventListener('pointerdown', away)
    document.addEventListener('keydown', esc)
    return () => {
      document.removeEventListener('pointerdown', away)
      document.removeEventListener('keydown', esc)
    }
  }, [open, floats])

  const body = (open || present) && (
    <div ref={panel} className={`hm-pop-panel hm-pop-panel--${anchor === 'trigger' ? align : anchor}`} style={panelStyle} {...(anchor !== 'trigger' && { role: open ? 'dialog' : undefined, 'aria-label': label })} {...(floats && { tabIndex: -1, inert: !open, 'data-closing': open ? undefined : '' })}>{children(() => setOpen(false))}</div>
  )
  return (
    <div className="hm-pop" ref={wrap} onBlur={(event) => {
      if (!keyboardNavigation || !open) return
      const next = event.relatedTarget as Node | null
      if (!next || (!wrap.current?.contains(next) && !panel.current?.contains(next))) setOpen(false)
    }}>
      {trigger({ toggle: () => setOpen(!open), open })}
      {anchor === 'trigger' ? body : body && createPortal(body, document.body)}
    </div>
  )
}
