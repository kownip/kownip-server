import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'
import { DEFAULT, clampBox, freeSpot, heightOf, sizeIndex, sizes, type Box } from '../mini'
import { takenIn } from './overModal'

/** Where the corner card sits and how big it is; remembered for the rest of the visit. `null` is the default corner. */
let remembered: Box | null = null
/** The width that the person chose with the size button. A small window can show less of it; it comes back in a larger one. */
let chosen = DEFAULT

/** Dragging the card by its picture, and stepping it through its three sizes. A drag past a few pixels is not a click, so the
    picture's click (open the player page) checks `moved` first. On a phone the card covers most of the width, so a finger that
    goes up or down scrolls the page (`touch-action: pan-y`), and one that goes sideways first takes the card, then moves it anywhere.
    The same holds for a pen, because `touch-action` applies to it too.
    Over a modal dialog (`over`) nothing scrolls under the card, so a finger takes it in any direction. There it starts where it
    covers no control of the dialog, and it finds a new place when the dialog's content comes in. After the person has moved it or
    scrolled the dialog, it stays. */
export function useMiniBox(root: RefObject<HTMLDivElement | null>, on: boolean, over: HTMLElement | null = null) {
  const [box, setBoxState] = useState<Box | null>(remembered)
  const moved = useRef(false)
  const release = useRef<() => void>(undefined)
  const [placed, setPlaced] = useState<{ over: HTMLElement; box: Box } | null>(null)
  const settled = useRef(false) // the person moved the card over this dialog, or scrolled the dialog
  const setBox = (b: Box) => {
    remembered = b
    setBoxState(b)
    if (over) { settled.current = true; setPlaced({ over, box: b }) }
  }

  useLayoutEffect(() => {
    if (!over) return
    settled.current = false
    let last: Box | null = null
    const place = () => {
      const css = root.current && getComputedStyle(root.current)
      const inset = (name: string) => parseFloat(css?.getPropertyValue(name) ?? '') || 0
      const from = last ?? remembered
      const next = freeSpot(chosen, from, innerWidth, innerHeight, takenIn(over), { top: inset('--pl-safe-top'), bottom: inset('--pl-safe-bottom') })
      if (last && next.x === last.x && next.y === last.y && next.w === last.w) return
      last = next
      setPlaced({ over, box: next })
    }
    place()
    const stay = () => { settled.current = true }
    const content = new MutationObserver(() => { if (!settled.current) place() })
    content.observe(over, { subtree: true, childList: true })
    over.addEventListener('scroll', stay, { capture: true, passive: true })
    const resized = () => { last = null; place() }
    window.addEventListener('resize', resized)
    return () => {
      content.disconnect()
      over.removeEventListener('scroll', stay, { capture: true })
      window.removeEventListener('resize', resized)
    }
  }, [root, over])

  // The window shrinking (a phone that turns) can leave the card off screen or too big.
  useEffect(() => {
    if (!on) return
    const fit = () => setBoxState((b) => (b ? (remembered = clampBox({ ...b, w: chosen }, innerWidth, innerHeight)) : b))
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [on])

  // A press ends with the corner card: its window listeners must not move a card that is not there.
  useEffect(() => {
    if (!on) return
    return () => release.current?.()
  }, [on])

  const start = (e: ReactPointerEvent) => {
    if (e.button !== 0 || !root.current) return
    // A second finger does not take the card from the first. A new first finger or click replaces a press that lost its release.
    if (release.current && !e.isPrimary) return
    if ((e.target as HTMLElement).closest('button')) return
    const r = root.current.getBoundingClientRect()
    release.current?.()
    const from: Box = { x: r.left, y: r.top, w: chosen } // a drag moves the card and never changes its size
    const x0 = e.clientX, y0 = e.clientY
    moved.current = false
    const onMove = (m: PointerEvent) => {
      if (m.pointerId !== e.pointerId) return
      const dx = m.clientX - x0, dy = m.clientY - y0
      if (!moved.current && (Math.hypot(dx, dy) < 4 || (!over && e.pointerType !== 'mouse' && Math.abs(dy) >= Math.abs(dx)))) return
      moved.current = true
      setBox(clampBox({ ...from, x: from.x + dx, y: from.y + dy }, innerWidth, innerHeight))
    }
    // The browser cancels the pointer when it takes the touch to scroll the page.
    const end = () => {
      release.current = undefined
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onUp)
      // The click that follows the release is the drag's own; let it go by before clicks count again.
      window.setTimeout(() => { moved.current = false }, 0)
    }
    const onUp = (u: PointerEvent) => { if (u.pointerId === e.pointerId) end() }
    release.current = end
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onUp)
  }
  const shown = over ? (placed?.over === over ? placed.box : null) : box
  const size = sizeIndex(shown?.w ?? sizes(innerWidth, innerHeight)[1], innerWidth, innerHeight)
  /** Small, medium, large, then back to small. The bottom-right corner stays where it is, so the card grows up and left. */
  const cycle = () => {
    const r = root.current?.getBoundingClientRect()
    if (!r) return
    const w = sizes(innerWidth, innerHeight)[(size + 1) % 3]!
    chosen = w
    setBox(clampBox({ w, x: r.right - w, y: r.bottom - heightOf(w) }, innerWidth, innerHeight))
  }
  const style: CSSProperties | undefined = shown ? { left: shown.x, top: shown.y, right: 'auto', bottom: 'auto', width: shown.w } : undefined
  return { style, moved, start, size, cycle }
}
