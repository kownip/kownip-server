import { Fragment, useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { Link, NavLink, useLocation, useNavigate } from 'react-router'
import { usePhone } from '../hooks/usePhone'
import { Keycap, shortcutModifier } from '../components/KeyboardShortcut'
import { BackIcon } from '../icons/BackIcon'
import { CollapseIcon } from '../icons/CollapseIcon'
import { MoreIcon } from '../icons/MoreIcon'
import { usePressSpring } from '../motion/press'
import { reducedMotion, scrollBehavior } from '../motion/reducedMotion'
import { slideTo, switchTab } from './slide'
import { useTabLens } from './useTabLens'
import { type ShellItem, type ShellProps, visibleRailLinks } from './railTypes'

/** The link that has the glass (Shell.css): a page in a destination's own list, not the destination itself, which keeps only its colour.
    A tab hidden on the phone keeps its aria-current but has no box, and a link in a folded list (the side rail's own, or a
    fold inside it) is hidden even while it keeps one: then it is the first current link that shows. */
function currentLink(bar: HTMLElement): HTMLElement | undefined {
  const visible = Array.from(bar.querySelectorAll<HTMLElement>('a[aria-current="page"]'))
    .filter((el) => el.offsetWidth > 0 && !el.closest('.side-rail-sub[data-folded], .kow-collapse:not([data-open])'))
  return visible.find((el) => el.closest('.side-rail-sub')) ?? visible[0]
}

/** What the side rail looked like on the page before. Some pages mount their own Shell, so a move between them rebuilds
    the side rail; remembering this lets a sub-list of the new one start as it was and then fold or unfold to where it
    should be, instead of appearing there. */
export const before: { folded: Record<string, boolean | undefined>; left: number } = { folded: {}, left: 0 }

/** True when the last side rail went away a moment ago (a move between two pages), not after a visit elsewhere. */
const rebuilt = () => Date.now() - before.left < 1000

// A shortcut can replace the whole shell while Alt is still held.
let shortcutHeld = false

let shortcutFocus = false

let shortcutElement: HTMLAnchorElement | undefined

let shortcutHref: string | undefined

function restoreRailFocus(element?: HTMLAnchorElement) {
  shortcutFocus = true
  shortcutElement = element
  shortcutHref = element?.getAttribute('href') ?? undefined
  window.setTimeout(() => { shortcutFocus = false; shortcutElement = undefined; shortcutHref = undefined }, 3000)
}

function trackShortcutHold() {
  if (shortcutHeld) return
  shortcutHeld = true
  const release = (event: KeyboardEvent | FocusEvent) => {
    if (event instanceof KeyboardEvent && event.altKey) return
    shortcutHeld = false
    window.removeEventListener('keyup', release)
    window.removeEventListener('blur', release)
  }
  window.addEventListener('keyup', release)
  window.addEventListener('blur', release)
}

/** A destination's own list, folded like an accordion. On a fresh mount it starts as it was on the last page and
    settles to the right state after the first paint, so it opens or closes with the transition. Under reduced motion it is
    in the right state at once. */
function SubList({ item }: { item: ShellItem }) {
  const [settled, setFolded] = useState((rebuilt() ? before.folded[item.to] : undefined) ?? item.folded)
  const folded = reducedMotion() ? item.folded : settled
  useEffect(() => {
    before.folded[item.to] = item.folded
    let second = 0
    const first = requestAnimationFrame(() => { second = requestAnimationFrame(() => setFolded(item.folded)) })
    return () => { cancelAnimationFrame(first); cancelAnimationFrame(second) }
  }, [item.to, item.folded])
  return <div className="side-rail-sub" data-folded={folded || undefined} inert={folded}><div className="side-rail-sub-in">{item.sub}</div></div>
}

export function SideRail({ groups, exit, primary, morePath, open, onToggle }: Pick<ShellProps, 'groups' | 'exit' | 'primary' | 'morePath'> & { open: boolean; onToggle: () => void }) {
  const { pathname, search, key: visit } = useLocation()
  const navigate = useNavigate()
  const phone = usePhone()
  // Pressing the destination you are on (or a page inside it) folds its list, and pressing it again unfolds it. The fold
  // lasts for this visit only: any navigation resets it, so coming back to the page (even to the same path) unfolds it.
  const [fold, setFold] = useState<{ visit: string; set: ReadonlySet<string> }>({ visit, set: new Set() })
  const collapsed = fold.visit === visit ? fold.set : new Set<string>()

  const nav = useRef<HTMLElement>(null)
  const lens = useRef<HTMLDivElement>(null)
  useTabLens(nav, lens, phone)
  usePressSpring(nav, (el) => el.dataset.to, 'a[data-to]')
  const destinations = useRef({ groups, exit })
  useLayoutEffect(() => { destinations.current = { groups, exit } }, [groups, exit])
  const [keyHints, setKeyHints] = useState<Record<string, number>>({})
  const [goHints, setGoHints] = useState<Record<string, number>>({})
  const modifier = shortcutModifier()
  const hint = (key: string) => keyHints[key] ? <span className="side-rail-key-hint" aria-hidden="true"><Keycap>{modifier} {keyHints[key]}</Keycap></span> : null
  // The visible destinations are numbered in their on-screen order, including the exit and phone's More tab.
  useEffect(() => {
    const bar = nav.current
    if (!bar) return
    const clear = () => {
      bar.removeAttribute('data-key-hints')
      setKeyHints((current) => Object.keys(current).length ? {} : current)
    }
    const visibleLinks = () => visibleRailLinks(bar)
    const goHint = (event: Event) => {
      const numbers: Record<string, number> = {}
      if ((event as CustomEvent<boolean>).detail) visibleLinks().slice(0, 9).forEach((link, index) => { numbers[link.dataset.to ?? '__exit'] = index + 1 })
      setGoHints(numbers)
    }
    document.addEventListener('kow:go-hints', goHint)
    const goRail = (event: Event) => {
      const link = (event as CustomEvent<HTMLAnchorElement>).detail
      if (!bar.contains(link)) return
      const to = link.dataset.to
      if (!to) {
        const back = destinations.current.exit
        if (back?.onSelect) back.onSelect()
        else if (back?.href.startsWith('#')) void navigate(back.href.slice(1))
      } else if (to !== pathname) {
        const item = destinations.current.groups.flat().find((entry) => entry.to === to)
        restoreRailFocus()
        if (item?.onSelect) item.onSelect()
        else void slideTo(navigate, to, 'fade')
      }
    }
    document.addEventListener('kow:go-rail', goRail)
    const show = () => {
      const numbers: Record<string, number> = {}
      visibleLinks().slice(0, 9).forEach((link, index) => { numbers[link.dataset.to ?? '__exit'] = index + 1 })
      setKeyHints(numbers)
      bar.setAttribute('data-key-hints', '')
    }
    if (shortcutHeld) show()
    let focusFrame = 0
    if (shortcutFocus) focusFrame = requestAnimationFrame(() => {
      const nested = shortcutElement && bar.contains(shortcutElement) && !shortcutElement.closest('[inert]') ? shortcutElement :
        Array.from(bar.querySelectorAll<HTMLAnchorElement>('.side-rail-sub a')).find((link) => shortcutHref && link.getAttribute('href') === shortcutHref && !link.closest('[inert]'))
      ;(nested ?? visibleLinks().find((link) => link.getAttribute('aria-current') === 'page'))?.focus()
      shortcutFocus = false
      shortcutElement = undefined
      shortcutHref = undefined
    })
    const keydown = (event: KeyboardEvent) => {
      const target = event.target
      if (target instanceof Element && target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])')) { clear(); return }
      if (!event.defaultPrevented && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.isComposing &&
          target instanceof Element && bar.contains(target) && !document.querySelector('[role="dialog"], [role="menu"], dialog[open]')) {
        if (event.key === 'ArrowLeft') {
          const exit = destinations.current.exit
          const exitLink = bar.querySelector<HTMLAnchorElement>('.side-rail-list > li.exit > a')
          const currentLink = target.closest<HTMLAnchorElement>('a')
          if (event.repeat) { event.preventDefault(); return }
          if (currentLink?.closest('.side-rail-sub')) {
            const parent = currentLink.closest('.side-rail-sub')?.closest('li')?.querySelector<HTMLAnchorElement>(':scope > a[data-to]')
            if (parent) { event.preventDefault(); parent.focus(); return }
          }
          if (target.closest('.side-rail-list > li.exit')) {
            if (exit) {
              event.preventDefault()
              if (exit.onSelect) exit.onSelect('keyboard')
              else if (exit.href.startsWith('#')) void navigate(exit.href.slice(1))
              return
            }
          } else if (target.closest('.side-rail-list > li > a[data-to]') && exitLink) {
            event.preventDefault()
            exitLink.focus()
            return
          }
        }
        if (event.key === 'ArrowRight') {
          const main = bar.parentElement?.querySelector<HTMLElement>('main')
          const focusable = main?.querySelectorAll<HTMLElement>('a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])')
          const available = Array.from(focusable ?? []).filter((element) => !element.closest('[hidden], [inert], [aria-hidden="true"]') && element.getClientRects().length > 0)
          const destination = available.find((element) => element.closest('[data-rail-entry]')) ?? available[0]
          if (main) {
            event.preventDefault()
            ;(destination ?? main).focus({ preventScroll: true })
            destination?.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest', inline: 'nearest' })
            return
          }
        }
      }
      if (!event.defaultPrevented && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.isComposing && !event.repeat && (event.key.toLowerCase() === 'l' || event.key.toLowerCase() === 'h')) {
        if (document.querySelector('[role="dialog"], [role="menu"], dialog[open]')) return
        const to = event.key.toLowerCase() === 'l' ? '/library' : '/'
        event.preventDefault()
        if (to === '/library') restoreRailFocus()
        if (pathname !== to) void slideTo(navigate, to, 'fade')
        return
      }
      if (!event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && target instanceof HTMLAnchorElement && bar.contains(target)) {
        if (event.key === 'Enter' && !event.repeat) restoreRailFocus(target.closest('.side-rail-sub') ? target : undefined)
        if (event.key === ' ') { event.preventDefault(); if (!event.repeat) { restoreRailFocus(target.closest('.side-rail-sub') ? target : undefined); target.click() } return }
        const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
        const links = Array.from(bar.querySelectorAll<HTMLAnchorElement>('.side-rail-list > li.exit > a, .side-rail-list > li > a[data-to], .side-rail-sub a'))
          .filter((link) => !link.closest('[inert]') && link.getClientRects().length > 0)
        const index = links.indexOf(target)
        if (step && index >= 0) { event.preventDefault(); links[(index + step + links.length) % links.length]?.focus(); return }
      }
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing) { clear(); return }
      if (event.key === 'Alt') {
        if (!event.repeat) { trackShortcutHold(); show() }
        return
      }
      const match = /^Digit([1-9])$/.exec(event.code)
      if (!match || event.repeat || !bar.hasAttribute('data-key-hints')) return
      const link = visibleLinks()[Number(match[1]) - 1]
      if (!link) return
      event.preventDefault()
      restoreRailFocus()
      link.focus()
      link.click()
    }
    const keyup = (event: KeyboardEvent) => { if (!event.altKey) clear() }
    const startRailNavigation = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing || document.activeElement !== document.body || !['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(event.key)) return
      if (Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"], [role="menu"], dialog[open]')).some((el) => el.getClientRects().length > 0)) return
      const current = Array.from(bar.querySelectorAll<HTMLAnchorElement>('.side-rail-sub a[aria-current="page"]'))
        .find((link) => !link.closest('[hidden], [inert], [aria-hidden="true"]') && link.getClientRects().length > 0)
        ?? visibleLinks().find((link) => link.getAttribute('aria-current') === 'page')
      if (!current) return
      event.preventDefault()
      event.stopPropagation()
      current.focus()
    }
    window.addEventListener('keydown', startRailNavigation, true)
    window.addEventListener('keydown', keydown)
    window.addEventListener('keyup', keyup)
    window.addEventListener('blur', clear)
    return () => { cancelAnimationFrame(focusFrame); document.removeEventListener('kow:go-hints', goHint); document.removeEventListener('kow:go-rail', goRail); window.removeEventListener('keydown', startRailNavigation, true); window.removeEventListener('keydown', keydown); window.removeEventListener('keyup', keyup); window.removeEventListener('blur', clear); bar.removeAttribute('data-key-hints') }
  }, [navigate, pathname])
  // In a low window the list scrolls: a new page brings its link into view, at once and again when its list is unfolded.
  useLayoutEffect(() => {
    const bar = nav.current
    const list = bar?.querySelector<HTMLElement>('.side-rail-list')
    if (!bar || !list) return
    const reveal = () => {
      if (list.scrollHeight > list.clientHeight) currentLink(bar)?.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest' })
    }
    const revealing = requestAnimationFrame(reveal)
    const unfolded = (event: TransitionEvent) => {
      const target = event.target
      if (event.propertyName === 'grid-template-rows' && target instanceof HTMLElement && target.matches('.side-rail-sub, .kow-collapse')) reveal()
    }
    bar.addEventListener('transitionend', unfolded)
    return () => { cancelAnimationFrame(revealing); bar.removeEventListener('transitionend', unfolded) }
  }, [pathname, search, primary])

  const isMore = (pathname: string) =>
    !!primary && !!morePath && (pathname === morePath || groups.flat().some((item) => !primary.has(item.to) && (pathname === item.to || pathname.startsWith(`${item.to}/`))))

  return (
    <nav
      className="side-rail"
      id="main-nav"
      aria-label="Main"
      data-material="side-rail"
      data-lists={(open && !phone) || undefined}
      // A drag that starts on a link would start the browser's own drag of it.
      onDragStart={(event) => event.preventDefault()}
      ref={nav}
    >
      <ul className="side-rail-list">
        {/* Leaves this area for the rest of the app. Not a destination, so it is never the current one. */}
        {exit && (
          <>
            <li className="exit">
              <a href={exit.href} aria-label={exit.label} onClick={(e) => {
                if (exit.onSelect && !e.metaKey && !e.ctrlKey && !e.shiftKey) {
                  e.preventDefault()
                  exit.onSelect()
                }
              }}>
                <BackIcon />
                {hint('__exit')}
                {goHints.__exit && <span className="side-rail-go-hint" aria-hidden="true"><Keycap>{goHints.__exit}</Keycap></span>}
                <span className="lbl" style={{ '--len': exit.label.length } as CSSProperties}>{exit.label}</span>
                <span className="tip" aria-hidden="true" data-material="tip">{exit.label}</span>
              </a>
            </li>
            <li className="gap" aria-hidden="true" />
          </>
        )}
        {groups.map((group, n) => (
          <Fragment key={n}>
            {n > 0 && <li className="gap" aria-hidden="true" />}
            {group.map((item) => (
              <li key={item.to} className={primary && !primary.has(item.to) ? 'secondary' : undefined}>
                <NavLink
                  to={item.to}
                  data-to={item.to}
                  aria-label={item.badge ? `${item.label}, ${item.badgeLabel ?? item.badge}` : item.label}
                  onClick={(event) => {
                    // On the destination or anywhere inside it (a library under Browse), pressing it folds its list instead of leaving the page.
                    if (item.to === pathname || (item.sub && !item.leaveSub && pathname.startsWith(`${item.to}/`))) {
                      if (event.metaKey || event.ctrlKey || event.shiftKey) return
                      event.preventDefault()
                      if (item.sub) { const next = new Set(collapsed); if (!next.delete(item.to)) next.add(item.to); setFold({ visit, set: next }) }
                      return
                    }
                    if (event.metaKey || event.ctrlKey || event.shiftKey) return
                    event.preventDefault()
                    if (item.onSelect) item.onSelect()
                    else if (phone) {
                      const tabs = [...(nav.current?.querySelectorAll<HTMLElement>('.side-rail-list a[data-to]') ?? [])]
                      const here = tabs.findIndex((tab) => tab.getAttribute('aria-current') === 'page')
                      void switchTab(navigate, item.to, tabs.indexOf(event.currentTarget) >= here ? 1 : -1)
                    } else void slideTo(navigate, item.to, 'fade')
                  }}
                >
                  {item.icon}
                  {item.badge ? <span className="side-rail-badge" aria-hidden="true">{item.badge > 99 ? '99+' : item.badge}</span> : null}
                  {hint(item.to)}
                  {goHints[item.to] && <span className="side-rail-go-hint" aria-hidden="true"><Keycap>{goHints[item.to]}</Keycap></span>}
                  <span className="lbl" style={{ '--len': (phone ? (item.short ?? item.label) : item.label).length } as CSSProperties}>{phone ? (item.short ?? item.label) : item.label}</span>
                  <span className="tip" aria-hidden="true" data-material="tip">
                    {item.label}
                  </span>
                </NavLink>
                {item.sub && <SubList item={{ ...item, folded: item.folded || collapsed.has(item.to) }} />}
              </li>
            ))}
          </Fragment>
        ))}
        {/* Phone only: the rest of the destinations live on their own screen. */}
        {morePath && (
          <li className="more">
            <Link to={morePath} data-to={morePath} aria-label="More" aria-current={isMore(pathname) ? 'page' : undefined}>
              <MoreIcon />
              {hint(morePath)}
              {goHints[morePath] && <span className="side-rail-go-hint" aria-hidden="true"><Keycap>{goHints[morePath]}</Keycap></span>}
              <span className="lbl">More</span>
            </Link>
          </li>
        )}
      </ul>
      <div ref={lens} className="rail-lens" aria-hidden="true" inert />
      {/* Desktop only: collapses the side rail to icons or expands it again. The phone's bar has no wide state. */}
      <button
        type="button"
        className="side-rail-toggle"
        aria-label="Collapse sidebar"
        aria-expanded={open}
        aria-controls="main-nav"
        onClick={onToggle}
      >
        <CollapseIcon />
        {/* Wide: the words appear beside the icon on hover. Narrow: there is no room, so a tooltip says "Expand". */}
        {open
          ? <span className="hint" aria-hidden="true">Collapse</span>
          : <span className="tip" aria-hidden="true" data-material="tip">Expand sidebar</span>}
      </button>
    </nav>
  )
}
