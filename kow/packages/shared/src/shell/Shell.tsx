import { createContext, useContext, useEffect, useLayoutEffect, useRef, type ReactNode } from 'react'
import { Outlet, useLocation } from 'react-router'
import { KownipWordmark } from '../icons/KownipLogo'
import { KownipMark } from '../icons/KownipMark'
import { useHideOnScroll } from './useHideOnScroll'
import { useSidebar } from './useSidebar'
import './Shell.css'
import { type ShellProps } from './railTypes'
import { SideRail, before } from './SideRail'

/** The page frame the admin portal and the user preferences page share: a floating header, the side rail down the
    left (a tab bar on a phone) and the canvas the page scrolls in. The caller supplies the destinations and
    the header's account menu; the routes inside render through an Outlet. */
/** The header's middle and actions when a Shell gives none: the app puts its top nav (with Search) and its Watch Party button
    here once, so the admin portal (which cannot import the app) shows the same header. */
export const ShellBar = createContext<{ middle?: ReactNode; actions?: ReactNode }>({})

/** Whether a key press goes into a field with text. Escape there belongs to the field (a settings field puts the saved
    value back), so it does not leave the page and lose what is typed elsewhere on it. */
function inTextField(target: EventTarget | null) {
  return target instanceof HTMLElement && (target.isContentEditable || target.matches('textarea, select, input:not([type="checkbox"], [type="radio"], [type="range"], [type="button"])'))
}

export function Shell(props: ShellProps & { children?: ReactNode }) {
  const bar = useContext(ShellBar)
  const sidebar = useSidebar()
  const { pathname } = useLocation()
  const canvas = useRef<HTMLElement>(null)
  // Only the phone layout acts on this; wider screens keep the header where it is.
  const headerHidden = useHideOnScroll(canvas, pathname)

  useEffect(() => {
    if (!props.exitOnEscape || !props.exit) return
    const exit = props.exit
    const up = props.up
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || inTextField(event.target) ||
          document.querySelector('dialog[open], [role="dialog"], [role="menu"]')) return
      event.preventDefault()
      if (up) up()
      else if (exit.onSelect) exit.onSelect('keyboard')
      else window.location.href = exit.href
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [props.exitOnEscape, props.exit, props.up])

  // The CSS is scoped to this mark, so none of its rules reach the client's other screens.
  useLayoutEffect(() => {
    const root = document.documentElement
    root.dataset.shell = ''
    return () => { delete root.dataset.shell; before.left = Date.now() }
  }, [])

  // The canvas scrolls under the header, so its scrollbar is not subtracted from the header's width the way
  // it is on a page where the whole page scrolls. Hand the scrollbar's width to the header so its right
  // edge lines up with the content.
  const shell = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = canvas.current
    const root = shell.current
    if (!el || !root) return
    const measure = () => root.style.setProperty('--sb', `${el.offsetWidth - el.clientWidth}px`)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const watcher = new ResizeObserver(measure)
    watcher.observe(el)
    if (el.firstElementChild) watcher.observe(el.firstElementChild)
    return () => watcher.disconnect()
  }, [pathname])

  return (
    <div ref={shell} className={`app${sidebar.animate ? ' anim' : ''}`} data-side-rail={sidebar.open ? 'open' : 'closed'} data-header={headerHidden ? 'hidden' : 'shown'} data-phone-chrome={props.phone ? '' : undefined} data-phone-bar={props.phoneBar ? '' : undefined}>
      <header className={`topbar${props.barClassName ? ` ${props.barClassName}` : ''}`} data-material="bar">
        <a className="brand" href={props.brandHref} aria-label={props.brandLabel}>
          <KownipWordmark className="brand-name" aria-hidden="true" />
          <KownipMark className="brand-mark" aria-hidden="true" />
        </a>
        {props.middle ?? bar.middle}
        <div className="h-actions">
          {props.actions ?? bar.actions}
          {props.account}
        </div>
      </header>
      <SideRail groups={props.groups} exit={props.exit} primary={props.primary} morePath={props.morePath} open={sidebar.open} onToggle={sidebar.toggle} />
      {props.phone?.(headerHidden)}
      {props.phoneBar?.(headerHidden)}
      <main className="canvas" ref={canvas} tabIndex={-1}>
        {/* keyed by route so each page fades in instead of switching abruptly */}
        <div className="page" data-wide={props.wide === 'most' ? 'most' : props.wide ? '' : undefined} key={props.pageKey ? props.pageKey(pathname) : pathname}>
          {props.children ?? <Outlet />}
        </div>
      </main>
    </div>
  )
}
