import { useEffect, type RefObject } from 'react'
import { isKeyboardFocus, isKeyboardInput, scrollBehavior } from '@kow/shared'

const focusables = (root: Element, selector: string) => Array.from(root.querySelectorAll<HTMLElement>(selector)).filter(
  (el) => !el.hasAttribute('disabled') && !el.closest('[inert], [hidden], [role="menu"], .hm-pop-panel'),
)

/** The rows that scroll sideways on a title's page, and what the keys stop at in them. */
const TITLE_ROWS = '.hm-row, .shelf-row, .trailer-list, .shelf-fold:not([data-open])'
const TITLE_ITEMS = '.hm-open, .hm-card--all, .shelf-poster, .trailer-card, .shelf-unfold'

/** Arrow keys move between and within page sections. Tab keeps its normal browser behavior. */
export function useHomeScopes(ref: RefObject<HTMLElement | null>, skipHero = false) {
  useEffect(() => {
    const root = ref.current
    if (!root) return
    let pointerMode = false
    let heroHintActive = false
    const showHeroHint = () => {
      if (heroHintActive) return
      heroHintActive = true
      document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: true }))
    }
    const pointerStart = () => { pointerMode = true }
    const mouseNavigation = () => {
      pointerMode = true
      const active = document.activeElement
      if (active instanceof HTMLElement && root.contains(active) && !active.matches('input, textarea, select, [contenteditable="true"]')) active.blur()
    }
    document.addEventListener('kow:mouse-navigation', mouseNavigation)
    // Once the first shelf reaches the middle of the scrolling viewport, the hero is no longer the user's context.
    const canvas = root.closest<HTMLElement>('.canvas')
    let lastScrollTop = canvas?.scrollTop ?? 0
    const scrollAwayFromHero = () => {
      if (!canvas) return
      const movingDown = canvas.scrollTop > lastScrollTop
      lastScrollTop = canvas.scrollTop
      const active = document.activeElement
      const row = root.querySelector<HTMLElement>('.hm-row[data-hero-row]')
      if (!movingDown || !isKeyboardInput() || !row || !(active instanceof HTMLElement) || !active.closest('.hero')) return
      const viewport = canvas.getBoundingClientRect()
      if (row.getBoundingClientRect().top <= viewport.top + viewport.height / 2) active.blur()
    }
    canvas?.addEventListener('scroll', scrollAwayFromHero, { passive: true })
    // The last navigable item the pointer moved over: keyboard navigation starts there while the pointer is recent.
    const hoverable = '.hm-open, .hm-card--all, .td-pick, .td-chip, .big-row button, .hero-actions button, .hm-bar a[href], .hm-bar button, .hero'
    const hoverFresh = 3000
    let hover: { el: HTMLElement; at: number } | null = null
    const pointerOver = (e: PointerEvent) => {
      if (e.pointerType === 'touch' || !(e.target instanceof Element)) return
      const el = e.target.closest<HTMLElement>(hoverable) ?? e.target.closest('.hm-card')?.querySelector<HTMLElement>(hoverable) ?? null
      if (el) hover = { el, at: Date.now() }
    }
    const hovered = () => {
      const el = hover && Date.now() - hover.at < hoverFresh ? hover.el : null
      return el && el.isConnected && root.contains(el) && !(skipHero && el.matches('.hero')) && focusables(root, hoverable).includes(el) ? el : null
    }
    const bounce = (target: HTMLElement) => {
      target.classList.remove('hm-scope-pulse')
      void target.offsetWidth // restart when navigating within the focused hero
      target.classList.add('hm-scope-pulse')
    }
    const start = (e: KeyboardEvent) => {
      if (e.key === 'Tab') { pointerMode = false; return }
      const startingKey = ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.key)
      if (e.defaultPrevented || !startingKey || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
      const active = document.activeElement
      const titlePage = root.classList.contains('td')
      const fromPointer = pointerMode && active instanceof HTMLElement && root.contains(active) && !titlePage && !active.matches('input, textarea, select, [contenteditable="true"]')
      // A title's page gives its heading the focus when it opens: the keys start at its buttons.
      const onHeading = titlePage && active instanceof HTMLElement && active.matches('h1')
      if ((active !== document.body && !fromPointer && !onHeading) || document.querySelector('dialog[open], [role="dialog"], .pl[data-mode="full"]') || (active instanceof Element && active.closest('[role="menu"], [aria-haspopup="menu"][aria-expanded="true"]'))) return
      const hoveredTarget = hovered()
      const target = hoveredTarget ?? (titlePage ? root.querySelector<HTMLElement>('.big-row button') : skipHero ? root.querySelector<HTMLElement>('.hero-actions button, .hm-row .hm-open, .hm-row .hm-card--all') : root.querySelector<HTMLElement>('.hero'))
      if (!target) return
      e.preventDefault()
      e.stopPropagation()
      pointerMode = false
      target.focus({ preventScroll: true })
      bounce(target)
      target.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest', inline: 'nearest' })
    }
    const keys = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.key === 'Tab') return
      const at = e.target as HTMLElement
      if (at.closest('[role="menu"], [role="dialog"], dialog, .hm-pop-panel')) return
      if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && at.closest('[aria-haspopup="menu"][aria-expanded="true"]')) return
      const bar = root.querySelector('.hm-bar')
      const hero = root.querySelector<HTMLElement>('.hero')
      const titlePage = root.classList.contains('td')
      const rows = Array.from(root.querySelectorAll(titlePage ? TITLE_ROWS : '.hm-row')).map((row) => focusables(row, titlePage ? TITLE_ITEMS : '.hm-open, .hm-card--all')).filter((row) => row.length)
      const episodes = focusables(root, '.td-pick')
      const scopes = [
        bar ? focusables(bar, 'a[href], button') : [],
        hero && !skipHero ? [hero] : [],
        focusables(root, '.td-back, .td-crumb-link'),
        titlePage ? focusables(root, '.big-row button') : hero ? focusables(hero, '.hero-actions button') : [],
        focusables(root, '.td-chip'),
        episodes,
        rows.flat(),
      ].filter((scope) => scope.length)
      let s = scopes.findIndex((scope) => scope.includes(at))
      const episodeRow = at.closest('.td-ep')
      if (s < 0 && episodeRow) s = scopes.findIndex((scope) => scope === episodes)
      if (s < 0) return
      const go = (to?: HTMLElement, scroll = true) => {
        e.preventDefault(); e.stopPropagation()
        if (!to) return
        to.dataset.keyboardNavigation = ''
        to.focus({ preventScroll: true })
        delete to.dataset.keyboardNavigation
        bounce(to)
        if (scroll && !to.matches('.td-pick')) to.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest', inline: 'nearest' })
      }
      const rowIndex = rows.findIndex((row) => row.includes(at))
      const firstEpisode = episodeRow && episodes[0] === episodeRow.querySelector('.td-pick')
      const verticalScope = (e.key === 'ArrowDown' && rowIndex < 0 && !episodeRow) ||
        (e.key === 'ArrowUp' && ((rowIndex === 0) || (rowIndex < 0 && (!episodeRow || firstEpisode))))
      if (verticalScope) {
        const backwards = e.key === 'ArrowUp'
        const next = scopes[s + (backwards ? -1 : 1)]
        if (!next) return
        const target = next.find((item) => item.matches('.td-chip[aria-pressed="true"]')) ??
          (!backwards && at.closest('.hero') ? next.find((item) => item.closest('[data-hero-current]')) : undefined) ?? next[0]!
        const enteringRows = rows.some((row) => row.includes(target))
        go(target, !enteringRows && !target.matches('.td-chip'))
        if (enteringRows) target.scrollIntoView?.({ behavior: scrollBehavior(), block: 'center', inline: 'nearest' })
        if (target === hero || (backwards && target.closest('.hero-actions, .big-row, .td-back, .hm-bar'))) window.scrollTo({ top: 0, behavior: scrollBehavior() })
        return
      }
      if (at === hero && (e.key === 'Enter' || e.key === ' ')) {
        const action = hero.querySelector<HTMLElement>(e.key === 'Enter' ? '[data-hero-play]' : '[data-hero-details]')
        if (action) { e.preventDefault(); e.stopPropagation(); action.click() }
        return
      }
      if (at === hero && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
        e.preventDefault(); e.stopPropagation()
        hero.dispatchEvent(new CustomEvent('hero-step', { detail: e.key === 'ArrowRight' ? 1 : -1 }))
        bounce(hero)
        return
      }
      if (episodeRow) {
        if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
          const pick = episodeRow.querySelector<HTMLElement>('.td-pick')
          const controls = [pick, ...focusables(episodeRow, '.td-disc, .td-acts button, .td-kebab')].filter((el): el is HTMLElement => !!el)
          const direction = e.key === 'ArrowRight' ? 1 : -1
          let index = controls.indexOf(at) + direction
          while (controls[index]?.matches('.td-disc')) index += direction
          return go(controls[index])
        }
        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
          const pick = episodeRow.querySelector<HTMLElement>('.td-pick')
          return go(episodes[episodes.indexOf(pick!) + (e.key === 'ArrowDown' ? 1 : -1)])
        }
      }
      if (rowIndex >= 0 && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
        const row = rows[rowIndex]!
        const col = row.indexOf(at)
        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          const other = rows[rowIndex + (e.key === 'ArrowDown' ? 1 : -1)]
          const target = other?.[Math.min(col, other.length - 1)]
          go(target, false)
          target?.scrollIntoView?.({ behavior: scrollBehavior(), block: 'center', inline: 'nearest' })
          return
        }
        return go(row[col + (e.key === 'ArrowRight' ? 1 : -1)])
      }
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
      const items = scopes[s]!
      const i = items.indexOf(at) + (e.key === 'ArrowRight' ? 1 : -1)
      const target = s === 0 ? items[(i + items.length) % items.length] : items[i]
      go(target)
      if (target?.matches('.td-chip')) target.click()
    }
    root.addEventListener('keydown', keys)
    document.addEventListener('keydown', start, true)
    root.addEventListener('pointerdown', pointerStart)
    root.addEventListener('pointermove', pointerOver)
    const enteredFocus = (event: FocusEvent) => {
      const target = event.target as HTMLElement
      if (target.matches('.td-chip') && (isKeyboardInput() || target.hasAttribute('data-keyboard-navigation')) && !(event.relatedTarget instanceof Element && event.relatedTarget.closest('.td-chips'))) {
        target.closest('.td-lhead')?.scrollIntoView?.({ block: 'start', behavior: scrollBehavior() })
      }
      if (!root.classList.contains('td') && target.closest('.hero-actions')) {
        if (!(event.relatedTarget instanceof Element && event.relatedTarget.closest('.hero-actions'))) {
          heroHintActive = false
          document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: false }))
        }
        return
      }
      if (!isKeyboardFocus(target) && !target.hasAttribute('data-keyboard-navigation')) return
      if (root.classList.contains('td') && target.matches('.td-pick') && target.closest('[data-episode-playable]')) {
        if (!(event.relatedTarget instanceof Element) || !event.relatedTarget.closest('.td-scroll')) {
          document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: 'episode' }))
        }
        return
      }
      if (target.matches('.hero')) {
        showHeroHint()
        return
      }
      if (!target.matches('.hm-open, .hm-card--all') || !target.closest('.hm-row')) return
      if ((event.relatedTarget as HTMLElement | null)?.closest('.hm-row')) return
      document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: true }))
    }
    root.addEventListener('focusin', enteredFocus)
    const leaveHintArea = (event: FocusEvent) => {
      const from = event.target instanceof Element ? event.target : null
      const to = event.relatedTarget instanceof Element ? event.relatedTarget : null
      if (root.classList.contains('td')) {
        if (from?.closest('.td-scroll') && !to?.closest('.td-scroll')) document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: false }))
        return
      }
      const fromRows = !!from?.closest('.hm-row')
      const fromHero = !!from?.closest('.hero')
      if ((fromRows && !to?.closest('.hm-row')) || (fromHero && !to?.closest('.hero'))) {
        if (fromHero) heroHintActive = false
        document.dispatchEvent(new CustomEvent('kow:poster-hint', { detail: false }))
      }
    }
    const lostFocus = (event: FocusEvent) => { leaveHintArea(event); (event.target as HTMLElement).classList.remove('hm-scope-pulse') }
    root.addEventListener('focusout', lostFocus)
    return () => { canvas?.removeEventListener('scroll', scrollAwayFromHero); document.removeEventListener('kow:mouse-navigation', mouseNavigation); root.removeEventListener('keydown', keys); document.removeEventListener('keydown', start, true); root.removeEventListener('pointerdown', pointerStart); root.removeEventListener('pointermove', pointerOver); root.removeEventListener('focusout', lostFocus); root.removeEventListener('focusin', enteredFocus) }
  }, [ref, skipHero])
  useEffect(() => {
    if (!skipHero) return
    const root = ref.current
    const active = document.activeElement
    if (active instanceof HTMLElement && active.matches('.hero') && root?.contains(active)) {
      root.querySelector<HTMLElement>('.hm-row .hm-open, .hm-row .hm-card--all')?.focus({ preventScroll: true })
    }
  }, [ref, skipHero])
}
