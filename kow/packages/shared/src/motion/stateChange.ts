import { useEffectEvent, useLayoutEffect, useRef, type RefObject } from 'react'
import { SPRING, glide, glideAt } from './spring'

/** The icon of a button whose state changed: it is squeezed and springs back (percent of its size). */
const squeeze = (el: HTMLElement) => {
  const { from: [x = 0], speed: [v = 0] } = glideAt(el, 1)
  glide(el, { from: [x], speed: [v - 420], spring: SPRING.bouncy, frame: ([at = 0]) => ({ scale: `${1 + at / 100}` }) })
}

/** The words of a button whose state changed: the new ones come up into place. */
const rise = (el: HTMLElement) => {
  glide(el, { from: [100], spring: SPRING.travel, frame: ([at = 0]) => ({ translate: `0 ${at * 0.4}%`, opacity: 1 - Math.min(1, Math.abs(at) / 100) }) })
}

/** The motion of a button that turns a state over (Set watched, Monitor, Pin). Put the ref on the button: when `state`
    changes, its `[data-state-icon]` is squeezed and springs back, and its `[data-state-text]` comes up. An icon with no mark is
    the `svg` of the button. Nothing moves when the button first shows, or while `state` is undefined (the button has no
    state, or it still loads). Under reduced motion nothing moves (MOTION.md). */
export function useStateChange<E extends HTMLElement>(state: string | boolean | undefined): RefObject<E | null> {
  const button = useRef<E>(null)
  const shown = useRef(state)
  const play = useEffectEvent(() => {
    const el = button.current
    const icon = el?.querySelector<HTMLElement>('[data-state-icon]') ?? el?.querySelector<HTMLElement>('svg')
    const text = el?.querySelector<HTMLElement>('[data-state-text]')
    if (icon) squeeze(icon)
    if (text) rise(text)
  })
  useLayoutEffect(() => {
    const before = shown.current
    shown.current = state
    if (before !== undefined && state !== undefined && before !== state) play()
  }, [state])
  return button
}
