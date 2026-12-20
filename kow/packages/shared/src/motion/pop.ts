import { useEffectEvent, useLayoutEffect, useState } from 'react'
import { afterTransition } from './afterTransition'
import './pop.css'

/** Makes a panel grow out of its trigger: the point that it grows from is the middle of the trigger, on the edge of the panel
    that is nearest to it. `at` is the panel's corner in screen pixels, not its box on the screen: that one is smaller while the
    panel grows. `zoom` is the zoom that the panel is drawn at. */
export function growFrom(panel: HTMLElement, trigger: Element, at: { left: number; top: number }, zoom = 1) {
  const from = trigger.getBoundingClientRect()
  const inside = (px: number, size: number) => Math.round(Math.max(0, Math.min(px / zoom, size)))
  const x = inside((from.left + from.right) / 2 - at.left, panel.offsetWidth)
  const y = inside((from.top + from.bottom) / 2 - at.top, panel.offsetHeight)
  panel.style.transformOrigin = `${x}px ${y}px`
}

/** Keeps a panel with the class `kow-pop` (pop.css) in the page while it goes away. Draw the panel while `present`, and give it
    `data-closing` and `inert` while it is not `open`: a panel that goes takes no press and no focus. Its other work (listeners,
    its role) ends with `open`. `panel` gives the glass; the attributes can also be on the box that holds it. A panel with no transition (the keys opened it) goes at once. */
export function usePop(open: boolean, panel: () => Element | null | undefined): { present: boolean } {
  const [present, setPresent] = useState(open)
  const find = useEffectEvent(() => panel())
  if (open && !present) setPresent(true)
  useLayoutEffect(() => {
    if (open || !present) return
    const el = find()
    const gone = () => setPresent(false)
    if (!(el instanceof HTMLElement) || !el.getAnimations?.().length) { gone(); return }
    return afterTransition(el, 'opacity', gone)
  }, [open, present])
  return { present: open || present }
}
