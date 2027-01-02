import { createPortal } from 'react-dom'
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type Ref,
  type RefObject,
} from 'react'
import { CheckIcon, CloseIcon, QualityIcon, SearchIcon, Switch, growFrom, useMenuEntry, useOverlayRoot, usePop } from '@kow/shared'
import './PlaybackMenu.css'

export type PlaybackTab = 'quality' | 'audio' | 'subtitles' | 'other'

export interface PlaybackOption {
  key: string
  label: string
  badge?: string
  checked: boolean
  onSelect: () => void
}

/** A setting that is on or off. A change keeps the menu open. */
export interface PlaybackSwitch {
  key: string
  label: string
  hint?: string
  checked: boolean
  onChange: (checked: boolean) => void
}

export interface PlaybackCategory {
  id: PlaybackTab
  label: string
  icon: React.ReactNode
  disabled?: boolean
  unavailableNote?: string
  options?: PlaybackOption[]
  switches?: PlaybackSwitch[]
  footer?: React.ReactNode
}

export interface PlaybackMenuHandle {
  openTab: (tab: PlaybackTab) => void
}

interface PlaybackMenuProps {
  ref?: Ref<PlaybackMenuHandle>
  categories: PlaybackCategory[]
  container?: RefObject<HTMLElement | null>
  onOpenChange?: (open: boolean) => void
}

const HAS_POPOVER = typeof HTMLElement !== 'undefined' && typeof HTMLElement.prototype.showPopover === 'function'
const SEARCH_THRESHOLD = 6

/** Unified player settings menu: a left icon rail switches between Quality, Audio, Subtitles and Other settings in one scrollable glass panel. */
export function PlaybackMenu({ ref, categories, container, onOpenChange }: PlaybackMenuProps) {
  const [open, setOpen] = useState(false)
  const [tab, setTab] = useState<PlaybackTab>('quality')
  const [query, setQuery] = useState('')
  const openChanged = useEffectEvent((next: boolean) => { onOpenChange?.(next) })
  useEffect(() => { openChanged(open) }, [open])

  const wrap = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const { present } = usePop(open, () => panel.current)
  const searchInput = useRef<HTMLInputElement>(null)
  const id = useId()
  const overlayRoot = useOverlayRoot()

  const active = categories.find((c) => c.id === tab && !c.disabled) ?? categories.find((c) => !c.disabled) ?? categories[0]!

  const close = useCallback((returnFocus: boolean) => {
    setOpen(false)
    setQuery('')
    if (returnFocus) trigger.current?.focus()
  }, [])

  useMenuEntry(open, () => panel.current, () => close(true))

  const selectTab = useCallback((next: PlaybackTab) => {
    setTab(next)
    setQuery('')
  }, [])

  useImperativeHandle(ref, () => ({
    openTab: (next) => {
      const target = categories.find((c) => c.id === next)
      if (!target || target.disabled) return
      setTab(next)
      setQuery('')
      setOpen(true)
    },
  }), [categories])

  useEffect(() => {
    if (!open) return
    // Let clicks outside reach their target after closing the panel, matching the player's previous controls.
    const onDocClick = (event: MouseEvent) => {
      const target = event.target as Node
      if (wrap.current?.contains(target) || panel.current?.contains(target)) return
      close(false)
    }
    // Escape closes the open panel wherever focus is: Safari does not focus a button on click, so the key can start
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
  }, [open, close])

  const place = useCallback(() => {
    const leader = trigger.current
    const menu = panel.current
    if (!leader || !menu) return
    // On a phone held upright the panel spans the window (PlaybackMenu.css places it); the player's phone layout starts at 700px.
    const spans = (window.matchMedia?.('(max-width: 700px) and (orientation: portrait)').matches ?? false)
    menu.toggleAttribute('data-span', spans)
    const rect = leader.getBoundingClientRect()
    // The player zooms the menu with its controls (PlayerHost.css): its size on the screen is the zoomed one, and the
    // browser zooms the left and top that are set on it as well, so they are given in its own unzoomed pixels.
    const zoom = Number.parseFloat(getComputedStyle(menu).zoom) || 1
    // Not its box on the screen: that one is smaller while the panel grows.
    const width = menu.offsetWidth * zoom
    const height = menu.offsetHeight * zoom
    const gap = 8
    const margin = 8
    const viewport = document.documentElement.clientWidth || window.innerWidth
    let left = rect.right - width
    left = Math.min(Math.max(margin, left), Math.max(margin, viewport - width - margin))
    let top = rect.bottom + gap
    let drop = 'down'
    if (top + height > window.innerHeight - margin && rect.top - gap - height >= margin) {
      top = rect.top - gap - height
      drop = 'up'
    }
    top = Math.min(Math.max(margin, top), Math.max(margin, window.innerHeight - height - margin))
    menu.style.left = spans ? '' : `${Math.round(left / zoom)}px`
    menu.style.top = `${Math.round(top / zoom)}px`
    menu.dataset.drop = drop
    growFrom(menu, leader, { left: spans ? margin : left, top }, zoom)
  }, [])

  useLayoutEffect(() => {
    if (!open) return
    const menu = panel.current
    if (menu && HAS_POPOVER && !menu.matches(':popover-open')) menu.showPopover()
    place()
    const onMove = () => place()
    window.addEventListener('resize', onMove)
    window.addEventListener('scroll', onMove, true)
    return () => {
      window.removeEventListener('resize', onMove)
      window.removeEventListener('scroll', onMove, true)
    }
  }, [open, place])

  const options = active.options ?? []
  const showSearch = options.length > SEARCH_THRESHOLD
  const trimmed = query.trim().toLowerCase()
  const filtered = showSearch && trimmed
    ? options.filter((opt) => [opt.label, opt.badge].some((part) => part?.toLowerCase().includes(trimmed)))
    : options

  const onRailKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    event.preventDefault()
    const enabled = categories.filter((c) => !c.disabled)
    if (enabled.length < 2) return
    const idx = enabled.findIndex((c) => c.id === active.id)
    const step = event.key === 'ArrowDown' ? 1 : -1
    const next = enabled[(idx + step + enabled.length) % enabled.length]!
    selectTab(next.id)
    panel.current?.querySelector<HTMLButtonElement>(`.pm-tab[data-tab="${next.id}"]`)?.focus()
  }

  const onPanelKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      close(true)
      return
    }
    if (event.key === 'Tab') {
      close(false)
    }
    event.stopPropagation()
  }

  return (
    <div className="pm-wrap" ref={wrap}>
      <button
        ref={trigger}
        type="button"
        className="kow-glass kow-glass--control pl-btn"
        data-material="control"
        aria-label="Playback Settings"
        title="Playback Settings"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => {
          if (open) close(true)
          else { setQuery(''); setOpen(true) }
        }}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && open) {
            event.preventDefault()
            close(true)
          }
        }}
      >
        <QualityIcon />
      </button>
      {present && createPortal(
        <div
          ref={panel}
          id={id}
          className="kow-glass kow-glass--menu kow-pop pm-panel"
          role={open ? 'dialog' : undefined}
          data-closing={open ? undefined : ''}
          inert={!open}
          aria-label="Playback Settings"
          data-material="menu" data-press="none"
          popover={HAS_POPOVER ? 'manual' : undefined}
          onKeyDown={onPanelKeyDown}
          onClick={(event) => event.stopPropagation()}
          onDoubleClick={(event) => event.stopPropagation()}
        >
          {/* eslint-disable-next-line jsx-a11y/interactive-supports-focus -- focus lives on the tab buttons inside the rail */}
          <div className="pm-rail" role="tablist" aria-orientation="vertical" aria-label="Playback Categories" onKeyDown={onRailKeyDown}>
            {categories.map((cat) => (
              <button
                key={cat.id}
                type="button"
                role="tab"
                data-tab={cat.id}
                className="pm-tab"
                aria-selected={active.id === cat.id}
                aria-label={cat.label}
                title={cat.disabled ? (cat.unavailableNote ?? cat.label) : cat.label}
                disabled={cat.disabled}
                onClick={() => selectTab(cat.id)}
              >
                {cat.icon}
              </button>
            ))}
          </div>
          <div className="pm-body" role="tabpanel" aria-label={active.label}>
            <div className="pm-head">
              <span className="pm-title">{active.label}</span>
              {showSearch && (
                <span className="pm-count">{filtered.length} of {options.length}</span>
              )}
            </div>
            {showSearch && (
              <div className="pm-search-wrap">
                <label className="pm-search">
                  <SearchIcon />
                  <input
                    ref={searchInput}
                    type="search"
                    className="pm-search-input"
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    placeholder={`Filter ${active.label.toLowerCase()}…`}
                    aria-label={`Filter ${active.label}`}
                  />
                  {query && (
                    <button
                      type="button"
                      className="pm-search-clear"
                      aria-label="Clear Filter"
                      onClick={() => { setQuery(''); searchInput.current?.focus() }}
                    >
                      <CloseIcon />
                    </button>
                  )}
                </label>
              </div>
            )}
            <div className="pm-scroll">
              {active.switches?.map((s) => (
                <div key={s.key} className="pm-switch">
                  <Switch label={s.label} hint={s.hint} checked={s.checked} onChange={s.onChange} />
                </div>
              ))}
              {showSearch && filtered.length === 0 ? (
                <div className="pm-empty">{`No matches for "${query.trim()}"`}</div>
              ) : filtered.map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  role="menuitemradio"
                  aria-checked={opt.checked}
                  className={`pm-opt${opt.checked ? ' selected' : ''}`}
                  onClick={() => {
                    close(true)
                    opt.onSelect()
                  }}
                >
                  <span className="pm-opt-label">{opt.label}</span>
                  {opt.badge && <span className="pm-opt-badge">{opt.badge}</span>}
                  {opt.checked && <CheckIcon className="pm-check" />}
                </button>
              ))}
            </div>
            {active.footer && <div className="pm-foot">{active.footer}</div>}
          </div>
        </div>,
        container?.current ?? overlayRoot,
      )}
    </div>
  )
}
