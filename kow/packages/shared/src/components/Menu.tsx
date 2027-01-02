import { createPortal } from 'react-dom'
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  type RefObject,
} from 'react'
import type { GlassRole } from '../materials/materials'
import { BackIcon } from '../icons/BackIcon'
import { CheckIcon } from '../icons/CheckIcon'
import { ChevronIcon } from '../icons/ChevronIcon'
import { SearchIcon } from '../icons/SearchIcon'
import { TOUCH_QUERY } from '../layoutQueries'
import { growFrom, usePop } from '../motion/pop'
import { isKeyboardFocus } from '../hooks/inputModality'
import { KeyboardShortcut } from './KeyboardShortcut'
import { useOverlayRoot } from './ModalLayer'
import { useMenuEntry } from '../shell/useLayerEntry'
import './Menu.css'

export type MenuEntry =
  | 'separator'
  /** A non-interactive label above a run of entries. */
  | { group: string }
  | {
      label: string
      onSelect: () => void
      /** A 20px icon drawn before the label. */
      icon?: ReactNode
      /** Keyboard shortcut displayed at the end of the row. */
      shortcut?: string
      /** State of a single-choice or multi-choice entry; see `selection` on the menu. */
      checked?: boolean
      /** A setting that turns on and off by itself, in a menu of actions: a menuitemcheckbox with a check mark at
          the end while `checked`, and no wash. It does not need `selection` on the menu. */
      toggle?: boolean
      /** `danger`: an action that removes or ends something, in the danger colour. */
      tone?: 'danger'
      /** The entry cannot be chosen (it is busy). */
      disabled?: boolean
      /** Choosing it keeps the menu open, so the entry can show its own progress (Sign out). */
      keepOpen?: boolean
      /** A stable identity for an entry whose label changes. Defaults to the label. */
      key?: string
    }
  /** A choice with a list of its own, which takes the menu's place under a way back. `value` is the one chosen now. In the list `checked` marks
      it: the entries are menuitemradios. */
  | { label: string; items: MenuEntry[]; value?: string; icon?: ReactNode; key?: string }

/**
 * What `checked` means, and therefore which ARIA role an entry gets. It is deliberately separate
 * from `closeOnSelect`: a single-choice menu may stay open, and a checklist may close.
 */
export type MenuSelection = 'single' | 'multiple'

interface MenuProps {
  /** Optional class for a particular menu panel. */
  panelClassName?: string
  /** Accessible name of the menu panel. */
  label: string
  /** Trigger content. */
  children: ReactNode
  triggerClassName: string
  /** Disable the trigger and close the menu. */
  disabled?: boolean
  /** Set when the trigger shows no text of its own. */
  triggerLabel?: string
  /** Native tooltip; defaults to the trigger's label. */
  triggerTitle?: string
  /**
   * A custom tip below the trigger, shown on hover and keyboard focus. Setting it replaces the
   * native title for this trigger; menus that leave it out keep their title.
   */
  triggerTip?: ReactNode
  /** Right-align `triggerTip` to the trigger's edge, for a trigger near the viewport's right side. */
  triggerTipEnd?: boolean
  /** Gives the trigger a chrome material role, for a trigger that shows glass (on hover, say) like other controls. */
  triggerMaterial?: GlassRole
  /** Single-choice entries are menuitemradio, multi-choice entries are menuitemcheckbox. */
  selection?: MenuSelection
  items: MenuEntry[]
  /** A field above a long list that leaves only the entries with the typed words. `none` is said when there are none. */
  search?: { label: string; none: string }
  /** Non-interactive block above the items (the account name). */
  header?: ReactNode
  /** Non-interactive line below the items (what the choice is doing right now). */
  footer?: ReactNode
  /** "start" aligns the panel to the trigger's left edge on a phone. */
  phoneAlign?: 'end' | 'start'
  /** Open from the trigger's left edge at every width, for a trigger at the left of its page. */
  alignStart?: boolean
  /** Keep the panel open after an item is chosen. Behaviour only, not semantics. */
  closeOnSelect?: boolean
  /** Let an outside click reach its target after closing the menu. */
  allowOutsideClick?: boolean
  /**
   * The element the panel is drawn into, read when it opens. When omitted or not mounted yet: the open modal dialog
   * that holds the menu, or `<body>`.
   * For a menu inside something that goes fullscreen (the player), which draws nothing outside itself.
   */
  container?: RefObject<HTMLElement | null>
  /** Open when the trigger receives keyboard focus. */
  openOnFocus?: boolean
  /** Let a surrounding directional navigation system handle arrows on the closed trigger. */
  navigateOnArrows?: boolean
  /** Up from the first entry returns to the trigger. */
  returnOnFirstUp?: boolean
  /** When opened by keyboard, focus the checked item (or the first item if none is checked). */
  focusSelectedOnKeyboardOpen?: boolean
  /** Told each time the panel opens or closes, for a host that must stay put while it is open. */
  onOpenChange?: (open: boolean) => void
  /** Open or close in response to a global navigation hint. */
  navigationHint?: boolean
}

type FocusTarget = 'first' | 'last' | 'selected' | null

/** Without the Popover API the panel stays a fixed element with a z-index. jsdom has none either. */
/** The browser has the Popover API (the top layer without a dialog). */
export const HAS_POPOVER = typeof HTMLElement !== 'undefined' && typeof HTMLElement.prototype.showPopover === 'function'

const ITEM_SELECTOR = '[role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"]'

/** Letters and digits only, so that "scifi" and "sci fi" find "Sci-Fi & Fantasy". */
const plain = (text: string): string => text.normalize('NFD').toLowerCase().replaceAll('&', 'and').replace(/[^\p{L}\p{N}]/gu, '')

/** The entries with every typed word, without the lines and labels between them. */
function matching(items: MenuEntry[], query: string): MenuEntry[] {
  const words = query.split(/\s+/).map(plain).filter(Boolean)
  if (words.length === 0) return items
  return items.filter((entry) => typeof entry === 'object' && 'label' in entry && words.every((word) => plain(entry.label).includes(word)))
}

const isGroup = (entry: MenuEntry): entry is { group: string } =>
  typeof entry === 'object' && 'group' in entry
type Nested = Extract<MenuEntry, { items: MenuEntry[] }>
const isNested = (entry: MenuEntry): entry is Nested => typeof entry === 'object' && 'items' in entry

export function Menu({
  panelClassName,
  label,
  children,
  triggerClassName,
  disabled = false,
  triggerLabel,
  triggerTitle,
  triggerTip,
  triggerTipEnd = false,
  triggerMaterial,
  selection,
  items,
  search,
  header,
  footer,
  phoneAlign = 'end',
  alignStart = false,
  closeOnSelect = true,
  allowOutsideClick = false,
  container,
  onOpenChange,
  openOnFocus = false,
  navigateOnArrows = false,
  returnOnFirstUp = false,
  focusSelectedOnKeyboardOpen = false,
  navigationHint,
}: MenuProps) {
  const [open, setOpen] = useState(false)
  // The global navigation sequence opens and dismisses this otherwise independent menu: only a change of the hint counts.
  const [hint, setHint] = useState<boolean>()
  if (hint !== navigationHint) {
    setHint(navigationHint)
    if (navigationHint !== undefined) setOpen(navigationHint)
  }
  // Close an open menu when its host disables the trigger.
  if (disabled && open) setOpen(false)
  const openChanged = useEffectEvent((next: boolean) => { onOpenChange?.(next) })
  useEffect(() => { openChanged(open) }, [open])
  const wrap = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const pending = useRef<FocusTarget>(null)
  const field = useRef<HTMLInputElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const [query, setQuery] = useState('')
  /** The entry whose own list is open. */
  const [inside, setInside] = useState<string>()
  const list = items.find((entry): entry is Nested => isNested(entry) && (entry.key ?? entry.label) === inside)
  const level = list && inside
  const shown = search ? matching(items, query) : list ? list.items : items
  const searchable = search !== undefined
  const { present } = usePop(open, () => panel.current)
  const id = useId()
  const overlayRoot = useOverlayRoot()

  const entries = useCallback(
    () => Array.from(panel.current?.querySelectorAll<HTMLElement>(ITEM_SELECTOR) ?? []),
    [],
  )

  /** Focus an entry and keep it inside the panel's scroll area. */
  const focusAt = useCallback((target: Exclude<FocusTarget, null>) => {
    const list = entries()
    const entry = target === 'selected' ? list.find((item) => item.getAttribute('aria-checked') === 'true') ?? list[0] : target === 'first' ? list[0] : list[list.length - 1]
    if (!entry) return
    entry.focus()
    entry.scrollIntoView?.({ block: 'nearest' })
  }, [entries])

  const close = useCallback((returnFocus: boolean) => {
    setOpen(false)
    if (returnFocus) trigger.current?.focus()
  }, [])

  useMenuEntry(open, () => panel.current, () => close(true))

  const openWith = (target: FocusTarget) => {
    pending.current = target
    setQuery('')
    setInside(undefined)
    setOpen(true)
  }

  useEffect(() => {
    if (!open) return
    if (pending.current) {
      focusAt(pending.current)
      pending.current = null
    } else if (searchable) {
      entries().find((item) => item.getAttribute('aria-checked') === 'true')?.scrollIntoView?.({ block: 'nearest' })
      // On a touch screen the keyboard would hide the list, so it waits for a tap on the field.
      if (!window.matchMedia?.(TOUCH_QUERY).matches) field.current?.focus()
    }
    // By default, dismiss without activating a row or button underneath the menu.
    const onDocClick = (event: MouseEvent) => {
      const target = event.target as Node
      if (wrap.current?.contains(target) || panel.current?.contains(target)) return
      setOpen(false)
      if (!allowOutsideClick) {
        event.stopPropagation()
        event.preventDefault()
      }
    }
    // Escape closes the open menu wherever focus is: Safari does not focus a button on click, so the key can start
    // outside the menu. Nothing behind the menu gets the key.
    const onDocKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      close(true)
    }
    document.addEventListener('click', onDocClick, true)
    document.addEventListener('keydown', onDocKeyDown, true)
    return () => {
      document.removeEventListener('click', onDocClick, true)
      document.removeEventListener('keydown', onDocKeyDown, true)
    }
  }, [open, focusAt, close, allowOutsideClick, searchable, entries])

  // Open upward when a trigger near the bottom edge (the last row's ⋯) has more room above. This
  // writes the attribute before paint, so the panel never shows in the wrong place.
  const place = useCallback(() => {
    const leader = trigger.current
    const menu = panel.current
    if (!leader || !menu) return
    // The panel is drawn at the trigger's zoom (a zoomed hero or bar), so it grows with the button that opened it. The
    // panel is portalled out of the zoomed parts: it gets the zoom itself. Its size and the trigger's box are in screen
    // pixels; `left` and `top` are in the panel's own zoomed pixels, so they are divided by the zoom.
    const zoom = leader.currentCSSZoom ?? 1
    menu.style.zoom = String(zoom / (menu.parentElement?.currentCSSZoom ?? 1))
    const rect = leader.getBoundingClientRect()
    const width = menu.offsetWidth * zoom
    const height = menu.offsetHeight * zoom
    const gap = 8
    const margin = 8
    // The fixed panel lives in the layout viewport, which excludes a classic scrollbar.
    const viewport = document.documentElement.clientWidth || window.innerWidth
    const start = alignStart || (phoneAlign === 'start' && viewport <= 860)
    let left = start ? rect.left : rect.right - width
    left = Math.min(Math.max(margin, left), Math.max(margin, viewport - width - margin))
    let top = rect.bottom + gap
    let drop = 'down'
    if (top + height > window.innerHeight - margin && rect.top - gap - height >= margin) {
      top = rect.top - gap - height
      drop = 'up'
    }
    top = Math.min(Math.max(margin, top), Math.max(margin, window.innerHeight - height - margin))
    menu.style.left = `${Math.round(left) / zoom}px`
    menu.style.top = `${Math.round(top) / zoom}px`
    menu.dataset.drop = drop
    // A panel over its trigger keeps its height while a search makes the list shorter: the field stays in its place.
    if (searchable && drop === 'up') menu.style.minHeight = `${menu.offsetHeight}px`
    growFrom(menu, leader, { left, top }, zoom)
  }, [phoneAlign, alignStart, searchable])

  useLayoutEffect(() => {
    if (!open) return
    // The top layer draws the panel above everything (drawers, previews, the header) without a z-index.
    // A popover is hidden until shown, so show it before `place` measures it. Without the Popover API
    // the panel shows as a fixed element with its z-index, as before.
    const menu = panel.current
    if (menu && HAS_POPOVER && !menu.matches(':popover-open')) menu.showPopover()
    place()
    const onMove = () => place()
    window.addEventListener('resize', onMove)
    // Capture catches the table's own horizontal scroller as well as the page.
    window.addEventListener('scroll', onMove, true)
    return () => {
      window.removeEventListener('resize', onMove)
      window.removeEventListener('scroll', onMove, true)
    }
  }, [open, place])

  // Another list in the same panel: it gets a new place, and the keys go on in it.
  const went = useRef<string>(undefined)
  useLayoutEffect(() => {
    if (!open) { went.current = undefined; return }
    if (went.current === level) return
    const from = went.current
    went.current = level
    panel.current?.scrollTo?.(0, 0)
    place()
    const all = entries()
    ;(level ? all[0] : all.find((entry) => entry.dataset.list === from))?.focus({ preventScroll: true })
  }, [open, level, place, entries])

  const onTriggerKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && (open || !navigateOnArrows)) {
      event.preventDefault()
      const target = event.key === 'ArrowDown' ? 'first' : 'last'
      // An open trigger can still take the keys: move into the panel instead of doing nothing.
      if (open) focusAt(target)
      else openWith(target)
    } else if (event.key === 'Tab' && open) {
      // Tabbing off the trigger leaves the menu behind; it should not stay open over the page.
      setOpen(false)
    }
  }

  const onPanelKeyDown = (event: KeyboardEvent) => {
    const list = entries()
    const index = list.indexOf(document.activeElement as HTMLElement)
    const move = (next: number) => {
      event.preventDefault()
      list[(next + list.length) % list.length]?.focus()
    }
    const inField = event.target === field.current
    if (inField && ['Home', 'End'].includes(event.key)) return
    if (inField && event.key === 'Enter') {
      event.preventDefault()
      if (query.trim() && !event.nativeEvent.isComposing) list[0]?.click()
      return
    }
    // A letter on an entry goes on with the search.
    if (searchable && !inField && event.key.length === 1 && event.key !== ' ' && !event.metaKey && !event.ctrlKey && !event.altKey) {
      field.current?.focus()
      return
    }
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (index === -1) return focusAt('first')
      move(index + 1)
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      if (searchable && index === 0) { field.current?.focus(); return }
      if (returnOnFirstUp && index === 0) { trigger.current?.focus(); return }
      // ArrowUp with nothing focused lands on the last item, not the second-to-last.
      if (index === -1) return focusAt('last')
      move(index - 1)
    } else if (event.key === 'ArrowRight' && list[index]?.dataset.list) {
      event.preventDefault()
      list[index]!.click()
    } else if (event.key === 'ArrowLeft' && level) {
      event.preventDefault()
      setInside(undefined)
    } else if (event.key === 'Home') {
      event.preventDefault()
      focusAt('first')
    } else if (event.key === 'End') {
      event.preventDefault()
      focusAt('last')
    } else if (event.key === 'Tab') {
      close(false)
    }
  }

  const choose = (event: ReactMouseEvent<HTMLButtonElement>, entry: { onSelect: () => void; keepOpen?: boolean }) => {
    const keep = !closeOnSelect || entry.keepOpen === true
    if (!keep) close(true)
    entry.onSelect()
    // A keep-open entry re-renders in place: keep keyboard focus on the item just chosen.
    if (keep) event.currentTarget.focus()
  }

  const row = (entry: MenuEntry, index: number) => {
    if (entry === 'separator') return <div key={`sep${index}`} className="sep" role="separator" />
    if (isGroup(entry)) {
      return (
        <div key={`group${index}`} className="menu-group" role="presentation">
          {entry.group}
        </div>
      )
    }
    if (isNested(entry)) {
      const name = entry.key ?? entry.label
      return (
        <button key={`list-${name}`} type="button" className="has-icon" role="menuitem" aria-haspopup="menu" data-list={name} tabIndex={-1}
          onClick={() => setInside(name)}>
          {entry.icon}
          <span>{entry.label}</span>
          {entry.value !== undefined && <span className="menu-value">{entry.value}</span>}
          <ChevronIcon className="menu-next" />
        </button>
      )
    }
    const choice = level ? 'single' : selection
    const role = entry.toggle
      ? 'menuitemcheckbox'
      : entry.checked === undefined || choice === undefined
      ? 'menuitem'
      : choice === 'single'
        ? 'menuitemradio'
        : 'menuitemcheckbox'
    const selected = entry.checked === true && !entry.toggle
    return (
      <button
        key={`${role}-${entry.key ?? entry.label}`}
        type="button"
        disabled={entry.disabled}
        className={[selected && 'selected', (entry.icon || entry.toggle) && 'has-icon', entry.toggle && 'is-toggle'].filter(Boolean).join(' ') || undefined}
        data-tone={entry.tone}
        role={role}
        aria-checked={role === 'menuitem' ? undefined : Boolean(entry.checked)}
        tabIndex={-1}
        onClick={(event) => choose(event, entry)}
      >
        {entry.icon}
        {entry.icon || entry.toggle ? <span>{entry.label}</span> : entry.label}
        {entry.toggle && <CheckIcon className="menu-check" data-on={entry.checked ? '' : undefined} />}
        {entry.shortcut && <span className="menu-shortcut" aria-hidden="true"><KeyboardShortcut keys={entry.shortcut} /></span>}
      </button>
    )
  }

  return (
    <div className="menu-wrap" ref={wrap} onBlur={(event) => {
      if (!openOnFocus || !open) return
      const next = event.relatedTarget as Node | null
      if (!next || (!wrap.current?.contains(next) && !panel.current?.contains(next))) setOpen(false)
    }}>
      <button
        ref={trigger}
        className={`${triggerClassName} menu-trigger`}
        type="button"
        disabled={disabled}
        data-material={triggerMaterial}
        aria-label={triggerLabel}
        title={triggerTip === undefined ? (triggerTitle ?? triggerLabel ?? label) : undefined}
        aria-haspopup={search ? 'dialog' : 'menu'}
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onFocus={(event) => { if (openOnFocus && (isKeyboardFocus(event.currentTarget) || event.currentTarget.hasAttribute('data-keyboard-navigation'))) setOpen(true) }}
        onClick={(event) => {
          if (open && openOnFocus && event.detail === 0) focusAt('first')
          else if (open) close(true)
          else openWith(focusSelectedOnKeyboardOpen && event.detail === 0 ? 'selected' : null)
        }}
        onKeyDown={onTriggerKeyDown}
      >
        {children}
        {triggerTip !== undefined && (
          <span className={`tip${triggerTipEnd ? ' tip-end' : ''}`} aria-hidden="true" data-material="tip">
            {triggerTip}
          </span>
        )}
      </button>
      {present && createPortal(
        // The panel is portalled out of the trigger's place: to <body>, or into the open modal dialog that holds the
        // menu (outside it the page is inert). No ancestor (the table's scroller or its masked cells) can clip or
        // contain it, and page CSS for the trigger's ancestors does not reach it. React events still bubble to the
        // trigger's React parents.
        <div
          ref={panel}
          id={id}
          className={`menu kow-pop${search ? ' has-search' : ''}${panelClassName ? ` ${panelClassName}` : ''}`}
          // A menu that goes away is no menu any more: it takes no key, no press and no focus.
          // With a search it is a dialog that holds the field and the menu, because a menu may hold only entries.
          role={open ? (search ? 'dialog' : 'menu') : undefined}
          data-closing={open ? undefined : ''}
          inert={!open}
          aria-label={label}
          data-material="menu" data-press="none"
          // Manual: this component closes the panel itself (outside click, Escape, Tab), with its own rules.
          popover={HAS_POPOVER ? 'manual' : undefined}
          onKeyDown={(event) => {
            onPanelKeyDown(event)
            event.stopPropagation()
          }}
          // The panel is outside the table's DOM, but React events still bubble to the row it belongs
          // to: a click or double click here must not select or open that row.
          onClick={(event) => event.stopPropagation()}
          onDoubleClick={(event) => event.stopPropagation()}
        >
          {header}
          {search ? (
            <>
              <label className="menu-search">
                <SearchIcon />
                <input ref={field} type="search" aria-label={search.label} placeholder={search.label} value={query} autoComplete="off" spellCheck={false}
                  onChange={(event) => { setQuery(event.target.value); scroller.current?.scrollTo?.(0, 0) }} />
              </label>
              <div ref={scroller} className="menu-list" role={open ? 'menu' : undefined} aria-label={label}>{shown.map(row)}</div>
              <p className="menu-none" role="status">{shown.length === 0 && search.none}</p>
            </>
          ) : list ? (
            <>
              <button type="button" className="has-icon menu-back" role="menuitem" tabIndex={-1} aria-label={`Back From ${list.label}`} onClick={() => setInside(undefined)}><BackIcon /><span>{list.label}</span></button>
              <div className="sep" role="separator" />
              {shown.map(row)}
            </>
          ) : shown.map(row)}
          {footer && <div className="menu-foot" role="presentation">{footer}</div>}
        </div>,
        container?.current ?? overlayRoot,
      )}
    </div>
  )
}
