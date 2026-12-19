import { useCallback, useEffect, useLayoutEffect, useRef, type MouseEvent, type PointerEvent } from 'react'
import { DOUBLE_TAP_MS, TAP_ACT_MS } from './constants'

export type TapSide = 'left' | 'right'

/** Returns which side seek zone a pointer event hit (outer 40% left or right), or `null` in the center zone or when the picture has no width yet. */
export function tapSide(clientX: number, rect: { left: number; width: number }): TapSide | null {
  if (rect.width <= 0) return null
  const ratio = (clientX - rect.left) / rect.width
  if (ratio < 0.4) return 'left'
  if (ratio > 0.6) return 'right'
  return null
}

type Gesture =
  | { kind: 'idle' }
  | { kind: 'pending'; side: TapSide; timer: number; wasUp: boolean }

export interface PictureTapOptions {
  enabled: boolean
  canSeek: boolean
  up: boolean
  onSingle: (touch: boolean, wasUp: boolean) => void
  /** `wasUp`: the controls were up before the first tap. The seek puts them back that way, so a double-tap never shows or hides them. */
  onSeek: (side: TapSide, wasUp: boolean) => void
}

/** Handles single-tap vs double-tap/double-click on the picture of the full player and the stage. In a side zone, a touch tap acts after
    TAP_ACT_MS and a mouse click (which only brings the buttons back during a load) after DOUBLE_TAP_MS. A second tap or click on the same side within DOUBLE_TAP_MS seeks,
    also after the single-tap action ran. */
export function usePictureTap(opts: PictureTapOptions) {
  const optsRef = useRef(opts)
  useLayoutEffect(() => {
    optsRef.current = opts
  })

  const tap = useRef<{ touch: boolean; wasUp: boolean }>({ touch: false, wasUp: false })
  const gesture = useRef<Gesture>({ kind: 'idle' })

  const cancel = useCallback(() => {
    const g = gesture.current
    if (g.kind !== 'idle') window.clearTimeout(g.timer)
    gesture.current = { kind: 'idle' }
  }, [])

  const off = !opts.enabled || !opts.canSeek
  useEffect(() => {
    if (off) cancel()
  }, [off, cancel])
  useEffect(() => cancel, [cancel])

  const onPointerDown = useCallback((e: PointerEvent<HTMLElement>) => {
    tap.current = { touch: e.pointerType === 'touch' || e.pointerType === 'pen', wasUp: optsRef.current.up }
  }, [])

  const onClick = useCallback((e: MouseEvent<HTMLElement>) => {
    const { touch, wasUp } = tap.current
    tap.current = { touch: false, wasUp: false }
    const side = tapSide(e.clientX, e.currentTarget.getBoundingClientRect())
    const single = () => optsRef.current.onSingle(touch, wasUp)
    if (!optsRef.current.canSeek || side === null) {
      cancel()
      single()
      return
    }

    const schedulePending = (nextSide: TapSide) => {
      if (!touch) {
        const timer = window.setTimeout(() => {
          gesture.current = { kind: 'idle' }
          single()
        }, DOUBLE_TAP_MS)
        gesture.current = { kind: 'pending', side: nextSide, timer, wasUp }
        return
      }
      const timer = window.setTimeout(() => {
        single()
        const close = window.setTimeout(() => { gesture.current = { kind: 'idle' } }, DOUBLE_TAP_MS - TAP_ACT_MS)
        gesture.current = { kind: 'pending', side: nextSide, timer: close, wasUp }
      }, TAP_ACT_MS)
      gesture.current = { kind: 'pending', side: nextSide, timer, wasUp }
    }

    const g = gesture.current
    if (g.kind === 'idle') {
      schedulePending(side)
      return
    }
    window.clearTimeout(g.timer)
    if (g.side === side) {
      gesture.current = { kind: 'idle' }
      optsRef.current.onSeek(side, g.wasUp)
    } else {
      schedulePending(side)
    }
  }, [cancel])

  return { onPointerDown, onClick, cancel }
}
