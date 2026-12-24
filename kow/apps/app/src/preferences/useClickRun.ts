import { useRef, type MouseEvent } from 'react'

/** A click this soon after the last one (ms), and this near to it (px), belongs to the same run of clicks. */
const RUN_MS = 1000
const RUN_NEAR = 4

/** For a list with buttons that move a row one place (`by`). A row leaves the pointer when it moves, so a run of clicks on one spot
    still moves the row it began with: not the row that is there then, and also while no button is there.
    Call `press` for a click on a button, and `again` in the `onClickCapture` of the list. */
export function useClickRun<K>(step: (key: K, by: 1 | -1) => void) {
  const run = useRef<{ key: K; by: 1 | -1; x: number; y: number; at: number }>(undefined)
  return {
    /** The keyboard (`detail` 0) begins no run: the focus goes with the row. */
    press({ detail, clientX: x, clientY: y, timeStamp: at }: MouseEvent, key: K, by: 1 | -1) {
      run.current = detail > 0 ? { key, by, x, y, at } : undefined
      step(key, by)
    },
    again(event: MouseEvent) {
      const last = run.current
      if (!last || event.detail === 0 || event.timeStamp - last.at > RUN_MS || Math.hypot(event.clientX - last.x, event.clientY - last.y) > RUN_NEAR) return
      event.preventDefault()
      event.stopPropagation()
      last.at = event.timeStamp
      step(last.key, last.by)
    },
  }
}
