import { RAIL_BAR_QUERY } from '@kow/shared'
import { useEffect, useRef, type MouseEvent, type PointerEvent } from 'react'

const HOLD_MS = 450
const HOLD_SLOP = 8

/** Press and hold on a card, as `DataTable` has it on a row: touch at any width, and a mouse at phone width. Spread
    `handlers` on the pressed element. With `enabled` false a hold does nothing. The click that ends the hold is not a choice: skip it when `swallowed` says so. */
export function useLongPress(onHold: () => void, enabled = true) {
  const hold = useRef<{ timer: number; x: number; y: number } | null>(null)
  const swallowClick = useRef(false)
  const cancel = () => {
    if (hold.current) window.clearTimeout(hold.current.timer)
    hold.current = null
  }
  useEffect(() => () => window.clearTimeout(hold.current?.timer), [])
  return {
    handlers: {
      onPointerDown: (event: PointerEvent) => {
        swallowClick.current = false
        if (!enabled || document.querySelector('[role="menu"]')) return
        if (event.pointerType !== 'touch' && !(event.button === 0 && window.matchMedia?.(RAIL_BAR_QUERY).matches)) return
        cancel()
        hold.current = {
          x: event.clientX,
          y: event.clientY,
          timer: window.setTimeout(() => {
            hold.current = null
            swallowClick.current = true
            navigator.vibrate?.(10)
            onHold()
          }, HOLD_MS),
        }
      },
      onPointerMove: (event: PointerEvent) => {
        const press = hold.current
        if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > HOLD_SLOP) cancel()
      },
      onPointerUp: cancel,
      onPointerCancel: cancel,
      onContextMenu: (event: MouseEvent) => {
        if (hold.current || swallowClick.current) event.preventDefault()
      },
    },
    swallowed: (event: MouseEvent) => {
      if (!swallowClick.current || event.detail === 0) return false
      swallowClick.current = false
      return true
    },
  }
}
