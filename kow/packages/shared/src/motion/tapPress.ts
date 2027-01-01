import { useEffect, type RefObject } from 'react'
import { afterSilence } from '../time/afterSilence'
import { afterTransition } from './afterTransition'
import { reducedMotion } from './reducedMotion'

/** How long a finger rests before it counts as a press (ms). A scroll or a swipe starts sooner, and shows no press. */
const REST_MS = 90
/** A finger that moves this far is a drag and not a press (px): the slop of the gestures. */
const SLOP = 10

/** Gives `box` the attribute `data-pressed` while it is pressed, for a press that CSS draws with `scale`. `:active` ends with the
    finger, so a quick tap shows nothing: here the press goes all the way in first, and then springs back. `part` is the piece
    that the press moves, when it is not the whole box. With reduced motion there is no press. */
export function useTapPress(box: RefObject<HTMLElement | null>, part?: string) {
  useEffect(() => {
    const el = box.current
    if (!el) return
    let held: { id: number; x: number; y: number } | undefined
    let pressed = false
    let isIn = false
    let stopWait = () => {}
    let stopIn = () => {}
    const release = () => {
      stopWait()
      stopIn()
      pressed = isIn = false
      el.removeAttribute('data-pressed')
    }
    const press = () => {
      if (pressed || reducedMotion()) return
      pressed = true
      el.setAttribute('data-pressed', '')
      stopIn = afterTransition((part && el.querySelector<HTMLElement>(part)) || el, 'scale', () => { isIn = true; if (!held) release() })
    }
    const leave = () => {
      held = undefined
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', drop)
    }
    const drop = () => { leave(); release() }
    const move = (event: PointerEvent) => {
      if (held && event.pointerId === held.id && Math.hypot(event.clientX - held.x, event.clientY - held.y) >= SLOP) drop()
    }
    const up = (event: PointerEvent) => {
      if (event.pointerId !== held?.id) return
      leave()
      stopWait()
      if (isIn) release()
      else press()
    }
    const down = (event: PointerEvent) => {
      if (!event.isPrimary || event.button !== 0) return
      drop()
      held = { id: event.pointerId, x: event.clientX, y: event.clientY }
      window.addEventListener('pointermove', move)
      window.addEventListener('pointerup', up)
      window.addEventListener('pointercancel', drop)
      if (event.pointerType === 'mouse') press()
      else stopWait = afterSilence(REST_MS, press)
    }
    el.addEventListener('pointerdown', down)
    return () => { drop(); el.removeEventListener('pointerdown', down) }
  }, [box, part])
}
