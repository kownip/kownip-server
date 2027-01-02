import { scrollBehavior } from '@kow/shared'

/** Scrolls an episode row into view. In the title sheet only the sheet's body moves: the page under the sheet keeps its
    place (scrollIntoView would also scroll the window). */
export function revealRow(row: HTMLElement) {
  const box = row.closest<HTMLElement>('.drawer-body')
  if (!box) { row.scrollIntoView?.({ block: 'nearest', inline: 'nearest', behavior: scrollBehavior() }); return }
  const r = row.getBoundingClientRect()
  const b = box.getBoundingClientRect()
  const by = r.top < b.top ? r.top - b.top : r.bottom > b.bottom ? r.bottom - b.bottom : 0
  if (by) box.scrollBy?.({ top: by, behavior: scrollBehavior() })
}

/** Scrolls an element to the top of what scrolls the page, less its scroll margin. */
export function scrollToStart(el: Element) {
  const box = el.closest<HTMLElement>('.drawer-body')
  if (!box) { el.scrollIntoView?.({ block: 'start', behavior: scrollBehavior() }); return }
  const margin = parseFloat(getComputedStyle(el).scrollMarginTop) || 0
  box.scrollBy?.({ top: el.getBoundingClientRect().top - box.getBoundingClientRect().top - margin, behavior: scrollBehavior() })
}
