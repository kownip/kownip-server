import { useLayoutEffect, type RefObject } from 'react'
import { pressedScale } from './pressable'
import { reducedMotion } from './reducedMotion'
import { tokenMs } from './time'

let released: { key: string; at: number } | undefined

/** A press that springs back after the page changed. A tap on a bar's button opens a page that draws the bar again, so the
    new button takes over the release of the old one, from where it was. `key` names the button. The press itself is
    the one of every button (pressable.ts). `selector` picks the buttons in `box`; without it `box` is the button.
    `part` names the piece of the button that the press shrinks, when it is not the whole button. */
export function usePressSpring(box: RefObject<HTMLElement | null>, key: (el: HTMLElement) => string | undefined, selector?: string, part?: string) {
  useLayoutEffect(() => {
    const root = box.current
    if (!root) return
    const buttons = selector ? [...root.querySelectorAll<HTMLElement>(selector)] : [root]
    const last = released
    const same = last && buttons.find((el) => key(el) === last.key)
    if (last && same) {
      const style = getComputedStyle(document.documentElement)
      const since = performance.now() - last.at
      const duration = tokenMs('--dur-slow')
      const moved = (part && same.querySelector<HTMLElement>(part)) || same
      if (since < duration && !reducedMotion() && typeof moved.animate === 'function') {
        moved.animate([{ scale: String(pressedScale(moved)) }, { scale: '1' }], { duration, easing: style.getPropertyValue('--ease-press').trim() || 'ease-out' }).currentTime = since
      }
    }
    const onClick = (event: MouseEvent) => {
      const target = event.target instanceof Element ? (selector ? event.target.closest<HTMLElement>(selector) : root) : null
      const name = target ? key(target) : undefined
      // A key press on a button is a click too, with no press to spring back from.
      if (name && event.detail > 0) released = { key: name, at: performance.now() }
    }
    root.addEventListener('click', onClick, true)
    return () => root.removeEventListener('click', onClick, true)
    // The bar is drawn anew on each page, twice when the page loads in two steps: one look as it arrives.
    // eslint-disable-next-line react-hooks/exhaustive-deps -- one look as it arrives, see above
  }, [])
}
