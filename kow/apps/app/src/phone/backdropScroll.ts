// The phone backdrop's scroll effect (Home's hero and the Title page's header): as the page scrolls down, the backdrop dims to half by
// the time half the hero has left the screen. It moves with the page, and has no speed of its own (backdropScroll.css says why).
import { useEffect, type RefObject } from 'react'
import './backdropScroll.css'

/** The dimmest the backdrop gets. */
const DIM_TO = 0.5

/** The backdrop's opacity for a page scrolled `scrollY` px over a hero `height` px tall. */
export function backdropDim(scrollY: number, height: number): number {
  return 1 - (1 - DIM_TO) * Math.min(1, Math.max(0, scrollY) / Math.max(1, height / 2))
}

/** True when CSS scroll-driven animations work here (Safari 26+, Chrome 115+). */
function scrollDriven(): boolean {
  return typeof CSS !== 'undefined' && typeof CSS.supports === 'function' && CSS.supports('animation-timeline: scroll()')
}

/** Writes `--bd-o` on `el` from the scroll of the window (or of the sheet `el` is in), once per frame. The CSS dims only the backdrop layer
    with it. Off while `on` is false. */
export function useBackdropScroll(el: RefObject<HTMLElement | null>, on: boolean) {
  useEffect(() => {
    const node = el.current
    if (!node || !on) return
    // Where the browser runs scroll-driven animations, the CSS does it on the compositor (backdropScroll.css): no script.
    if (scrollDriven()) return
    // Inside a sheet (a title page in a bottom sheet) the sheet's body scrolls, not the window.
    const box = node.closest<HTMLElement>('.drawer-body')
    const target: HTMLElement | Window = box ?? window
    let frame = 0
    const apply = () => {
      frame = 0
      // While a sheet pins the page (useScrollLock), scrollY reads 0: keep the backdrop where it was.
      if (!box && document.documentElement.hasAttribute('data-scroll-locked')) return
      node.style.setProperty('--bd-o', backdropDim(box ? box.scrollTop : window.scrollY, node.offsetHeight).toFixed(3))
    }
    const onScroll = () => { if (!frame) frame = requestAnimationFrame(apply) }
    apply()
    target.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      target.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
      node.style.removeProperty('--bd-o')
    }
  }, [el, on])
}
