import { useEffect, useState, type RefObject } from 'react'

/** The space between a tip and its item. */
const GAP = 8

interface Place { text: string; left: number; top: number; by: 'pointer' | 'focus' }

/** The name of the item under the pointer, or with the keyboard focus, in the collapsed side rail: every item gives it in
    `data-rail-tip`. It is one element beside the list and it is fixed, because the rail and its list clip what leaves them
    (they scroll in a low window, and the list fades out at its foot). It follows its item while the list scrolls or the rail
    changes its width. It repeats the item's accessible name, so it is hidden from assistive technology. */
export function RailTip({ rail }: { rail: RefObject<HTMLElement | null> }) {
  const [place, setPlace] = useState<Place>()
  const [on, setOn] = useState(false)
  useEffect(() => {
    const bar = rail.current
    if (!bar) return
    const itemAt = (target: EventTarget | null) => (target instanceof Element ? target.closest<HTMLElement>('[data-rail-tip]') : null)
    // The rail can collapse under the pointer, or with the focus on its button.
    let by: Place['by'] = 'pointer'
    let item = bar.querySelector<HTMLElement>('[data-rail-tip]:hover')
    if (!item && bar.contains(document.activeElement)) { item = itemAt(document.activeElement); by = 'focus' }
    const show = () => {
      const box = item?.getBoundingClientRect()
      const list = item?.closest('.side-rail-list')?.getBoundingClientRect()
      const middle = box ? box.top + box.height / 2 : 0
      // An item that is scrolled out of the list has no tip.
      if (!item || !box || (list && (middle < list.top || middle > list.bottom))) return setOn(false)
      // A wide window zooms the rail (Shell.css). The boxes are in screen pixels, and the tip's place is in zoomed ones.
      const zoom = bar.currentCSSZoom ?? 1
      setPlace({ text: item.dataset.railTip ?? '', left: box.right / zoom + GAP, top: middle / zoom, by })
      setOn(true)
    }
    const over = (event: PointerEvent) => { item = itemAt(event.target); by = 'pointer'; show() }
    const focus = (event: FocusEvent) => { item = itemAt(event.target); by = 'focus'; show() }
    const leave = () => { if (by === 'pointer') { item = null; show() } }
    const blur = () => { if (by === 'focus') { item = null; show() } }
    bar.addEventListener('pointerover', over)
    bar.addEventListener('pointerleave', leave)
    bar.addEventListener('focusin', focus)
    bar.addEventListener('focusout', blur)
    bar.addEventListener('scroll', show, true) // the list scrolls, and a scroll event does not bubble
    // It also reports once at the start, which shows the tip of the item that was there already.
    const watcher = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(show)
    watcher?.observe(bar)
    return () => {
      bar.removeEventListener('pointerover', over)
      bar.removeEventListener('pointerleave', leave)
      bar.removeEventListener('focusin', focus)
      bar.removeEventListener('focusout', blur)
      bar.removeEventListener('scroll', show, true)
      watcher?.disconnect()
    }
  }, [rail])
  if (!place) return null
  return <span className="side-rail-tip" aria-hidden="true" data-material="tip" data-on={on || undefined} data-by={place.by} style={{ left: place.left, top: place.top }}>{place.text}</span>
}
