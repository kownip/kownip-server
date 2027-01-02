// The mini player while a modal dialog is open (a title sheet, a form, a confirmation). The browser draws the dialog above
// the page and makes everything outside it inert. The <video> cannot move into the dialog: a move in the DOM can stop it.
// So the card is two popovers in the top layer, over the dialog: the player itself, which stays where it is in the DOM
// and shows the picture, and above it the card's controls, drawn inside the dialog, where they can be used.
import { useLayoutEffect, type RefObject } from 'react'
import { HAS_POPOVER } from '@kow/shared'
import type { Taken } from '../mini'

/** Shows the player, then its controls, above the dialog `over`. A later dialog covers them, so they are shown again over
    that one. A new address can make the player the card in the same render that removes a dialog ("Close the player?"). `over`
    is then that dialog, no longer in the page, until the next render: there is nothing to show above. */
export function useOverModal(root: RefObject<HTMLElement | null>, controls: RefObject<HTMLElement | null>, over: HTMLElement | null) {
  useLayoutEffect(() => {
    if (!over?.isConnected || !HAS_POPOVER) return
    const layers = [root.current, controls.current].filter((l) => l !== null)
    for (const l of layers) if (!l.matches(':popover-open')) l.showPopover()
    return () => { for (const l of layers) if (l.isConnected && l.matches(':popover-open')) l.hidePopover() }
  }, [root, controls, over])
}

const CONTROLS = 'button, a[href], input, select, textarea, [role="button"], [role="slider"]'
const HEADINGS = 'h1, h2, h3'
const TAKEN = `${CONTROLS}, ${HEADINGS}`
const MAIN = '.primary, .drawer-close, .drawer-back, .drawer-foot *'

/** The controls and headings of `dialog` that show in the window, where they stand once a sheet or a page that still slides in is in its place. */
export function takenIn(dialog: HTMLElement): Taken[] {
  const sheet = dialog.querySelector<HTMLElement>(':scope > :is(.drawer-bottom, .drawer-page)')
  const box = sheet?.getBoundingClientRect()
  const sliding = sheet && box ? { x: box.left - sheet.offsetLeft, y: box.top - sheet.offsetTop } : { x: 0, y: 0 }
  return [...dialog.querySelectorAll<HTMLElement>(TAKEN)].flatMap((el) => {
    if (el.closest('.pl') || el.closest('[aria-hidden="true"]')) return []
    const r = el.getBoundingClientRect()
    const moves = sheet?.contains(el)
    const x = r.left - (moves ? sliding.x : 0)
    const y = r.top - (moves ? sliding.y : 0)
    if (r.width < 2 || r.height < 2 || y + r.height <= 0 || y >= innerHeight) return []
    return [{ x, y, w: r.width, h: r.height, rank: el.matches(MAIN) ? 'main' : el.matches(HEADINGS) ? 'heading' : 'control' }]
  })
}

/** Calls `changed` when something in `dialog` can have moved: content comes or goes, or a control or a block of the body gets another
    size (a title picture that loads). Returns how to stop. */
export function watchTaken(dialog: HTMLElement, changed: () => void): () => void {
  const sizes = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(changed)
  const seen = new WeakSet<Element>()
  // An element that is observed again reports again: only new ones.
  const follow = () => dialog.querySelectorAll(`${TAKEN}, .drawer-body, .drawer-body > *`).forEach((el) => {
    if (seen.has(el) || el.closest('.pl')) return
    seen.add(el)
    sizes?.observe(el)
  })
  const content = new MutationObserver(() => { follow(); changed() })
  content.observe(dialog, { subtree: true, childList: true })
  follow()
  return () => { content.disconnect(); sizes?.disconnect() }
}
