import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react'
import { Link } from 'react-router'
import { ChevronIcon, Collapse, FoldToggle, PosterStrip, useStored } from '@kow/shared'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { LIBRARIES_PANE } from '../storageKeys'
import { LibraryActions } from './LibraryActions'
import { agoText, countText, detailText, titleCount, useRecentTitles, type Group, type Library, type Server } from './model'

export interface ShelvesProps {
  groups: Group[]
  isPinned: (id: string) => boolean
  onPin: (id: string) => void
  onInfo: (lib: Library, server: Server) => void
  serverOf: (lib: Library) => Server
}

/** A library as an accordion: its name, a line of facts and its actions in the header, a strip of recent titles inside. */
function Shelf({ lib, v, open, onToggle }: { lib: Library; v: ShelvesProps; open: boolean; onToggle: () => void }) {
  const recent = useRecentTitles(lib.id, 12, open) // a folded shelf asks for nothing
  const more = Math.max(0, (titleCount(lib) ?? 0) - (recent.data?.length ?? 0))
  const ago = agoText(lib.last_scan_at)
  const end = (
    <Link to={`/library/${lib.id}`} className="lb-end">
      <span className="lb-end-art"><ChevronIcon /><b>Open {lib.name}{more > 0 ? <><br />{more.toLocaleString('en-US')} more</> : null}</b></span>
    </Link>
  )
  return (
    <section className="lb-shelf" data-open={open || undefined} aria-label={lib.name}>
      {/* The whole row folds the shelf for a mouse; the chevron is the control for everyone else. The name is its own link. */}
      {/* eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-static-element-interactions -- the chevron button is the keyboard control */}
      <div className="lb-shelf-head" data-press onClick={(e) => { if (!(e.target as HTMLElement).closest('a, button')) onToggle() }}>
        <FoldToggle className="lb-shelf-toggle" open={open} label={`${open ? 'Hide' : 'Show'} ${lib.name}`} onToggle={onToggle} />
        <span className="lb-shelf-text">
          <span className="lb-shelf-line">
            <Link to={`/library/${lib.id}`} className="lb-shelf-link" aria-label={`Open ${lib.name}`}><b>{lib.name}</b><ChevronIcon /></Link>
            <span className="lb-sub">{countText(lib)}</span>
          </span>
          <span className="lb-sub">{[detailText(lib), ago ? `scanned ${ago}` : ''].filter(Boolean).join(' · ')}</span>
        </span>
        <LibraryActions open lib={lib} pinned={v.isPinned(lib.id)} onPin={() => v.onPin(lib.id)} onInfo={() => v.onInfo(lib, v.serverOf(lib))} />
      </div>
      <Collapse open={open}>
        {recent.data && recent.data.length > 0
          ? <PosterStrip label={lib.name} items={recent.data.map((t) => ({ ...t, badges: <PosterBadges facts={t.facts} />, badgeNames: <BadgeNames facts={t.facts} /> }))} focusable end={end} />
          : <p className="lb-sub lb-shelf-note">{recent.isPending ? 'Loading titles…' : 'Nothing here yet.'}</p>}
      </Collapse>
    </section>
  )
}

/** The libraries of one list as accordions. All start folded, so the page opens as a list of names. */
function ShelfList({ libs, v }: { libs: Library[]; v: ShelvesProps }) {
  const [opened, setOpened] = useState<string[]>([])
  const toggle = (id: string) => setOpened((o) => (o.includes(id) ? o.filter((x) => x !== id) : [...o, id]))
  return <div className="lb-shelf-list">{libs.map((l) => <Shelf key={l.id} lib={l} v={v} open={opened.includes(l.id)} onToggle={() => toggle(l.id)} />)}</div>
}

const PANE = { min: 180, max: 480, start: LIBRARIES_PANE.initial, step: 16 }
const clampPane = (w: number) => Math.min(PANE.max, Math.max(PANE.min, Math.round(w)))

/** The drag handle between the server pane and the shelves: pointer drag, or the arrow keys when focused. */
function PaneHandle({ width, onChange }: { width: number; onChange: (w: number) => void }) {
  const drag = (e: PointerEvent<HTMLDivElement>) => {
    const from = e.clientX
    const start = width
    const el = e.currentTarget
    el.setPointerCapture(e.pointerId)
    const move = (m: globalThis.PointerEvent) => onChange(clampPane(start + m.clientX - from))
    const end = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', end); el.removeEventListener('pointercancel', end) }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', end)
    el.addEventListener('pointercancel', end)
  }
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    const d = e.key === 'ArrowLeft' ? -PANE.step : e.key === 'ArrowRight' ? PANE.step : 0
    if (!d && e.key !== 'Home') return
    e.preventDefault()
    e.stopPropagation() // not the page's arrow navigation
    onChange(d ? clampPane(width + d) : PANE.start)
  }
  /* eslint-disable jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/no-noninteractive-tabindex -- a focusable
     separator is a widget in ARIA (the window splitter pattern); the rules do not know that */
  return <div className="lb-handle" data-press="none" role="separator" aria-orientation="vertical" aria-label="Resize Servers" aria-valuenow={width} aria-valuemin={PANE.min} aria-valuemax={PANE.max} tabIndex={0} onPointerDown={drag} onKeyDown={key} onDoubleClick={() => onChange(PANE.start)} />
  /* eslint-enable jsx-a11y/no-noninteractive-element-interactions, jsx-a11y/no-noninteractive-tabindex */
}

/** The libraries page: servers in a pane on the left, the chosen server's libraries as accordions on the right. A page with no
    servers to choose between (a pinned list, a single server) is the accordions alone. */
export function LibraryShelves({ v }: { v: ShelvesProps }) {
  const [pick, setPick] = useState<string>()
  const [width, setWidth] = useStored(LIBRARIES_PANE)
  const servers = v.groups.filter((g) => g.server)
  const split = useRef<HTMLDivElement>(null)
  // The split fills what is left of the canvas below it, so the pane and the shelves each scroll inside it. Measured
  // against the canvas, and again whenever the canvas or something above the split changes size.
  useLayoutEffect(() => {
    const el = split.current
    const canvas = el?.closest<HTMLElement>('.canvas')
    if (!el || !canvas) return
    const fit = () => {
      const below = el.getBoundingClientRect().top - canvas.getBoundingClientRect().top + canvas.scrollTop
      const pad = parseFloat(getComputedStyle(canvas).paddingBottom) || 0
      el.style.setProperty('--split-h', `${Math.max(360, Math.floor(canvas.clientHeight - below - pad))}px`)
    }
    fit()
    const watch = new ResizeObserver(fit)
    watch.observe(canvas)
    for (let at: Element | null = el; at && at !== canvas; at = at.parentElement) {
      for (let above = at.previousElementSibling; above; above = above.previousElementSibling) watch.observe(above)
    }
    return () => watch.disconnect()
  }, [servers.length])
  if (servers.length === 0) return <ShelfList libs={v.groups.flatMap((g) => g.libs)} v={v} />
  const current = servers.find((g) => g.server!.id === pick) ?? servers[0]!
  return (
    <div ref={split} className="lb-split" style={{ '--pane': `${clampPane(width)}px` } as CSSProperties}>
      <nav className="lb-group lb-servers" aria-label="Servers">
        <ul>
          {servers.map((g) => {
            const s = g.server!
            const selected = s.id === current.server!.id
            return (
              <li key={s.id} className="lb-row" data-selected={selected || undefined}>
                <button type="button" className="lb-pick" aria-pressed={selected} onClick={() => setPick(s.id)}>
                  <b>{s.name}</b>
                  <span>{s.host} · {g.libs.length} {g.libs.length === 1 ? 'library' : 'libraries'}{!s.online ? ' · Offline' : ''}</span>
                </button>
              </li>
            )
          })}
        </ul>
      </nav>
      <PaneHandle width={clampPane(width)} onChange={setWidth} />
      <ShelfList key={current.server!.id} libs={current.libs} v={v} />
    </div>
  )
}
