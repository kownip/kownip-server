import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from 'react'
import { useNavigate } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { GlobeIcon, Keycap, LibrariesIcon, LibraryIcon, SearchIcon, SettingsIcon, RECENT_SEARCHES, clearRecentSearches, getConfig, imageWidthFor, posterSrc, rememberSearch, searchHitPath, settingSuggestions, useAcquisition, useAuth, useScrollMark, useStored, SEARCH_MAX, type SearchHit } from '@kow/shared'
import { useChrome } from '../chrome'
import { useCatalogSearch } from '../useCatalogSearch'
import { adminHitPath, useAdminSearch } from '../adminHits'
import { SlashTip } from '../SlashTip'
import { fitSpot, getSpot, keptResults, resetSpot, setSpot, getLarge, toggleLarge, useLarge, useSpot, type Spot } from '../finderSpot'
import { settingAreasQuery } from '../../queries/search'
import { requestable, useMarkRequested } from '../../search/requests'
import type { CardHit } from '../../search/card/useTitle'
import type { RequestEntry } from '../../requests/model'
import { RequestResults } from './RequestResults'

/** Whether a key press is going into a text field, where `/` is just a character. */
export function isTyping(target: EventTarget | null) {
  const el = target as HTMLElement | null
  return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable)
}

const CHIPS = ['All', 'Titles', 'Libraries', 'My Requests', 'Settings'] as const
/** The filter an admin also gets: the admin portal's pages, settings, users and jobs. */
const SYSTEM_CHIP = 'Server Settings'
type Chip = (typeof CHIPS)[number] | typeof SYSTEM_CHIP
const SETTINGS = ['Card Size', 'Subtitles', 'Playback Quality']

/** One moss search hit: artwork, title, the second line moss composed, and the matched words of a field other
    than the title. */
function SearchResult({ hit, onOpen }: { hit: SearchHit; onOpen: () => void }) {
  const poster = posterSrc(hit.poster_url, getConfig().apiBase, imageWidthFor(80))
  return (
    <button type="button" className="hm-hit" onClick={onOpen}>
      {poster
        ? <span className="hm-mini hm-mini--poster" style={{ backgroundImage: `url("${poster}")` }} />
        : <span className="hm-mini hm-mini--glyph"><LibraryIcon /></span>}
      <span className="hm-ht">
        <b>{hit.title}</b>
        <span>{hit.subtitle}</span>
        {hit.snippet && <span className="hm-snip">{hit.snippet.map((seg, i) => (seg.match ? <mark key={i}>{seg.text}</mark> : seg.text))}</span>}
      </span>
    </button>
  )
}

/** The search panel. A film or series that no library holds goes to `onRequest` (its request card opens); any other
    hit opens its page. */
export function Finder({ close, onRequest }: { close: () => void; onRequest: (hit: CardHit) => void }) {
  const { Pane } = useChrome()
  const [q, setQ] = useState('')
  const field = useRef<HTMLInputElement>(null)
  useEffect(() => { field.current?.focus() }, [])
  const [chip, setChip] = useState<Chip>('All')
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  const acquisition = useAcquisition()
  const chips = (admin ? [...CHIPS, SYSTEM_CHIP] as const : CHIPS).filter((c) => acquisition || c !== 'My Requests')
  const needle = q.trim().toLowerCase()
  const navigate = useNavigate()
  // Titles, libraries and user settings come from moss; the client's own pages are listed here.
  const found = useCatalogSearch(q)
  const titles = useMarkRequested(found.titles.slice(0, 5))
  const system = useAdminSearch(q, admin)
  const pages = SETTINGS.filter((s) => needle && s.toLowerCase().includes(needle))
  // A query with a dot is the settings form (`playback.`, `user.`): moss lists the areas and keys it may search.
  const areas = useQuery({ ...settingAreasQuery(), enabled: needle.includes('.') })
  const suggestions = settingSuggestions(areas.data?.items ?? [], q)
  const [recents] = useStored(RECENT_SEARCHES)
  // The search page: with a query it opens on it, without one it opens empty.
  const slashHint = useCallback(() => panel.current?.querySelector<HTMLElement>('.hm-field kbd') ?? null, [])
  const toSearch = () => { const t = q.trim(); if (t) rememberSearch(t); navigate(t ? `/search?${new URLSearchParams({ q: t })}` : '/search'); close() }
  const open = (hit: SearchHit) => {
    rememberSearch(q)
    const path = searchHitPath(hit)
    if (requestable(hit)) onRequest(hit)
    else if (path) navigate(path)
    close()
  }
  const openRequest = (entry: RequestEntry) => {
    if (needle) rememberSearch(q)
    if (entry.titleId) navigate(`/title/${encodeURIComponent(entry.titleId)}`)
    else onRequest({ id: entry.metadataId, kind: entry.kind, title: entry.title ?? '', year: entry.year ?? undefined, poster_url: entry.posterUrl })
    close()
  }
  const showTitles = chip === 'All' || chip === 'Titles'
  // The wheel scrolls the results and stops at their ends, so it never carries on to scroll the page behind.
  const panel = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = panel.current
    if (!el) return
    const trap = (e: WheelEvent) => {
      const list = el.querySelector<HTMLElement>('.hm-results')
      const room = list ? list.scrollHeight - list.clientHeight : 0
      const atTop = !list || list.scrollTop <= 0
      const atEnd = !list || list.scrollTop >= room - 1
      if ((e.deltaY < 0 && atTop) || (e.deltaY > 0 && atEnd)) e.preventDefault()
    }
    el.addEventListener('wheel', trap, { passive: false })
    return () => el.removeEventListener('wheel', trap)
  }, [])
  // Arrows move through filters and results. Tab keeps its usual browser order.
  useEffect(() => {
    const el = panel.current
    if (!el) return
    const keys = (e: globalThis.KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return
      const at = e.target as HTMLElement
      const hits = [...el.querySelectorAll<HTMLElement>('.hm-hit')]
      const chips = [...el.querySelectorAll<HTMLElement>('.hm-chips button')]
      const go = (to?: HTMLElement | null) => { if (!to) return false; e.preventDefault(); to.focus(); return true }
      if (at === field.current) {
        // Enter picks the first result, the one marked while a query is typed (see `data-pick`).
        if (e.key === 'Enter' && !e.isComposing && field.current?.value.trim() && hits[0]) { e.preventDefault(); hits[0].click(); return }
        if (e.key === 'Enter' && !e.isComposing && !field.current?.value.trim()) { e.preventDefault(); el.querySelector<HTMLElement>('.hm-go')?.click(); return }
        if (e.key === 'ArrowDown') go(hits[0])
        return
      }
      const h = hits.indexOf(at)
      if (h >= 0) {
        if (e.key === 'ArrowDown') go(hits[(h + 1) % hits.length])
        else if (e.key === 'ArrowUp') go(hits[h > 0 ? h - 1 : hits.length - 1])
        return
      }
      const c = chips.indexOf(at)
      if (c < 0) return
      if (e.key === 'ArrowRight') go(chips[c + 1])
      else if (e.key === 'ArrowLeft') go(chips[c - 1])
    }
    el.addEventListener('keydown', keys)
    return () => el.removeEventListener('keydown', keys)
  }, [])
  // While a query is typed, the first result is the one Enter picks: it is marked after every render (the results come in
  // and change as you type).
  useEffect(() => {
    const list = panel.current?.querySelector('.hm-results')
    list?.querySelectorAll('.hm-hit[data-pick]').forEach((h) => h.removeAttribute('data-pick'))
    if (needle) list?.querySelector('.hm-hit')?.setAttribute('data-pick', '')
  })
  // The scrollbar of an enlarged panel shows only while the list is scrolling.
  const scrolled = useScrollMark()
  // The panel can be dragged by its grip (or moved with the arrow keys); the spot is kept in memory (finderSpot).
  const spot = useSpot()
  const large = useLarge()
  const pane = () => panel.current?.closest<HTMLElement>('.hm-pane') ?? null
  const shell = () => panel.current?.closest<HTMLElement>('.hm-pop-panel') ?? null
  // Where the panel stands at the default spot, ignoring its translation: it glides between spots, so where it is drawn
  // lags behind where it is going, and fitting by that would never settle. (The panel is fixed at left: 50%, and its
  // translation is half its width back, plus the spot.)
  const home = () => {
    const box = shell()
    return box ? { left: box.offsetLeft - box.offsetWidth / 2, right: box.offsetLeft + box.offsetWidth / 2, top: box.offsetTop } : { left: 0, right: 0, top: 0 }
  }
  // What the panel is made of besides its results (grip, field, chips, padding): the results get the rest of the window.
  const chrome = (el: HTMLElement) => el.offsetHeight - (el.querySelector<HTMLElement>('.hm-results')?.offsetHeight ?? 0)
  // How far down the results the last of the kept items ends, as drawn (the last one there is, if fewer; 0 if none).
  const shown = (el: HTMLElement) => {
    const list = el.querySelector<HTMLElement>('.hm-results')
    const hits = list?.querySelectorAll<HTMLElement>('.hm-hit')
    const last = hits?.length ? hits[Math.min(getLarge() ? 3 : 4, hits.length) - 1] : undefined
    return list && last ? last.getBoundingClientRect().bottom - list.getBoundingClientRect().top + list.scrollTop : 0
  }
  const keep = (to: Spot, el: HTMLElement) => {
    const edge = parseFloat(getComputedStyle(el).getPropertyValue('--gap')) || 0
    setSpot(fitSpot(home(), { x: 0, y: 0 }, to, { width: document.documentElement.clientWidth, height: window.innerHeight }, edge, chrome(el) + keptResults(getLarge(), shown(el))))
  }
  // Whenever the panel has been placed or resized, or the window shrinks, pull it back inside the window, and shorten
  // its results (which scroll) so the panel never runs past the bottom.
  const fit = useEffectEvent(() => {
    const el = pane()
    if (!el) return
    keep(spot, el)
    const edge = parseFloat(getComputedStyle(el).getPropertyValue('--gap')) || 0
    const room = window.innerHeight - home().top - spot.y - chrome(el) - edge
    el.querySelector<HTMLElement>('.hm-results')?.style.setProperty('--finder-room', `${Math.max(Math.floor(room), 0)}px`)
  })
  useLayoutEffect(() => { fit() }, [spot, large])
  useEffect(() => {
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [])
  // The panel is moved or resized with a glide (see `data-glide` in the CSS), which a drag must not have: it follows the
  // pointer. The attribute is set only for a moment, from here.
  const glide = useRef(0)
  const gliding = (on: boolean) => {
    window.clearTimeout(glide.current)
    const el = shell()
    if (!el) return
    if (on) { el.dataset.glide = ''; glide.current = window.setTimeout(() => gliding(false), 500) }
    else delete el.dataset.glide
  }
  const resize = () => { gliding(true); toggleLarge() }
  const recentre = () => { gliding(true); resetSpot() }
  // The panel grows over a moment; once it has, it may stick out of the window, so it is fitted again.
  const settled = useEffectEvent(() => { gliding(true); fit() })
  useEffect(() => {
    const el = shell()
    const done = (e: TransitionEvent) => { if (e.propertyName === '--finder-s') settled() }
    el?.addEventListener('transitionend', done)
    return () => el?.removeEventListener('transitionend', done)
  }, [])
  const drag = useRef<{ x: number; y: number; from: Spot } | null>(null)
  const grab = (e: React.PointerEvent<HTMLButtonElement>) => {
    const el = pane()
    if (!el || e.button !== 0) return
    gliding(false)
    e.currentTarget.setPointerCapture(e.pointerId)
    drag.current = { x: e.clientX, y: e.clientY, from: getSpot() }
  }
  const carry = (e: React.PointerEvent<HTMLButtonElement>) => {
    const d = drag.current
    const el = pane()
    if (!d || !el) return
    keep({ x: d.from.x + e.clientX - d.x, y: d.from.y + e.clientY - d.y }, el)
  }
  const nudge = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    const el = pane()
    const by = e.shiftKey ? 64 : 16
    const to: [number, number] | undefined = { ArrowLeft: [-by, 0], ArrowRight: [by, 0], ArrowUp: [0, -by], ArrowDown: [0, by] }[e.key] as [number, number] | undefined
    if (e.key === 'Enter') { e.preventDefault(); resize(); return }
    if (e.key === 'Home') { e.preventDefault(); recentre(); return }
    if (!el || !to) return
    e.preventDefault()
    const now = getSpot()
    keep({ x: now.x + to[0], y: now.y + to[1] }, el)
  }
  // A double click enlarges or shrinks; a triple click resets the position. The resize waits a moment for a third click
  // (and is dropped if it comes). If the resize has already happened, the third click takes it back. How long it waits
  // follows the user's own pace: a multiple of the gap between their first two clicks, within limits.
  const pending = useRef(0)
  const lastTap = useRef(0)
  useEffect(() => () => window.clearTimeout(pending.current), [])
  const tap = (e: React.MouseEvent) => {
    const gap = e.timeStamp - lastTap.current
    lastTap.current = e.timeStamp
    if (e.detail === 2) {
      window.clearTimeout(pending.current)
      pending.current = window.setTimeout(() => { pending.current = 0; resize() }, Math.min(Math.max(gap * 2, 120), 320))
    } else if (e.detail === 3) {
      if (pending.current) { window.clearTimeout(pending.current); pending.current = 0 } else toggleLarge()
      recentre()
    }
  }
  return (
    <Pane wide>
     <div ref={panel} className="hm-finder" data-large={large || undefined}>
      <button type="button" className="hm-grip" aria-label={`Move search: drag, or use the arrow keys. ${large ? 'Double-click or press Enter to make it smaller' : 'Double-click or press Enter to make it larger'}. Triple-click or press Home to put it back`} onPointerDown={grab} onPointerMove={carry} onPointerUp={() => { drag.current = null }} onPointerCancel={() => { drag.current = null }} onClick={tap} onKeyDown={nudge}>
        <span className="tip" aria-hidden="true" data-material="tip">
          <span className="tip-pointer">Drag to move · double-click to {large ? 'shrink' : 'enlarge'} · triple-click to reset</span>
          <span className="tip-keys">Arrow keys to move (Shift for further) · Enter to {large ? 'shrink' : 'enlarge'} · Home to reset</span>
        </span>
      </button>
      <div className="hm-search">
        <label className="hm-field"><SearchIcon /><input ref={field} type="search" placeholder="Search titles, libraries, settings" aria-label="Search" maxLength={SEARCH_MAX} aria-keyshortcuts="/" value={q} onChange={(e) => setQ(e.target.value)} />{!q && <Keycap aria-hidden="true">/</Keycap>}</label>
        <button type="button" className="hm-go" aria-label="Open Search Page" title="Open Search Page" onClick={toSearch}><SearchIcon /></button>
      </div>
      <div className="hm-chips" role="group" aria-label="Filter Results">
        {chips.map((c) => <button key={c} type="button" aria-pressed={chip === c} onClick={() => setChip(c)}>{c}</button>)}
      </div>
      <div className="hm-results" onScroll={scrolled}>
        {!needle && recents.length > 0 && <p className="hm-lab hm-lab--row">Recent searches <button type="button" className="hm-clear" onClick={() => { clearRecentSearches() }}>Clear</button></p>}
        {!needle && recents.map((r) => (
          <button key={r} type="button" className="hm-hit hm-hit--recent" onClick={() => setQ(r)}>
            <span className="hm-mini hm-mini--glyph"><SearchIcon /></span>
            <span className="hm-ht"><b>{r}</b></span>
          </button>
        ))}
        {suggestions.length > 0 && <p className="hm-lab">Settings Suggestions</p>}
        {suggestions.map((sug) => (
          <button key={sug} type="button" className="hm-hit" onClick={() => { setQ(sug); field.current?.focus() }}>
            <span className="hm-mini hm-mini--glyph"><SettingsIcon /></span>
            <span className="hm-ht"><b>{sug}</b></span>
          </button>
        ))}
        {showTitles && needle && <p className="hm-lab" aria-live="polite">Titles <span>{found.failed ? 'unavailable' : found.loading && found.titles.length === 0 ? '…' : found.titles.length}</span></p>}
        {showTitles && titles.map((h) => <SearchResult key={`${h.kind}:${h.id}`} hit={h} onOpen={() => open(h)} />)}
        {showTitles && needle && (
          <button type="button" className="hm-hit hm-hit--online" onClick={toSearch}>
            <span className="hm-mini hm-mini--glyph"><GlobeIcon /></span>
            <span className="hm-ht"><b>See all results for “{q.trim()}”</b><span>Filter further, or look it up online</span></span>
          </button>
        )}
        {(chip === 'All' || chip === 'Libraries') && found.libraries.length > 0 && <p className="hm-lab">Libraries <span>{found.libraries.length}</span></p>}
        {(chip === 'All' || chip === 'Libraries') && found.libraries.slice(0, chip === 'All' ? 2 : 5).map((h) => (
          <button key={h.id} type="button" className="hm-hit" onClick={() => open(h)}><span className="hm-mini hm-mini--glyph"><LibrariesIcon /></span><span className="hm-ht"><b>{h.title}</b><span>{h.subtitle}</span></span></button>
        ))}
        {(chip === 'All' || chip === 'Settings') && (found.settings.length > 0 || pages.length > 0) && <p className="hm-lab">Pages and Settings <span>{found.settings.length + pages.length}</span></p>}
        {(chip === 'All' || chip === 'Settings') && found.settings.slice(0, chip === 'All' ? 2 : 4).map((h) => (
          <button key={h.id} type="button" className="hm-hit" onClick={() => open(h)}><span className="hm-mini hm-mini--glyph"><SettingsIcon /></span><span className="hm-ht"><b>{h.title}</b><span>{h.subtitle}</span></span></button>
        ))}
        {(chip === 'All' || chip === 'Settings') && pages.slice(0, chip === 'All' ? 2 : 4).map((s) => (
          <button key={s} type="button" className="hm-hit" onClick={() => { rememberSearch(q); navigate('/preferences'); close() }}><span className="hm-mini hm-mini--glyph"><SettingsIcon /></span><span className="hm-ht"><b>{s}</b><span>Page</span></span></button>
        ))}
        {(chip === 'All' || chip === SYSTEM_CHIP) && needle && (system.hits.length > 0 || system.failed) && <p className="hm-lab">Server Settings <span>{system.failed ? 'unavailable' : system.hits.length}</span></p>}
        {(chip === 'All' || chip === SYSTEM_CHIP) && system.hits.slice(0, chip === 'All' ? 3 : 5).map((h) => (
          <button key={`${h.kind}:${h.id}`} type="button" className="hm-hit" onClick={() => { rememberSearch(q); navigate(adminHitPath(h)); close() }}><span className="hm-mini hm-mini--glyph"><SettingsIcon /></span><span className="hm-ht"><b>{h.title}</b><span>{h.subtitle}</span></span></button>
        ))}
        {chip === 'My Requests' && <RequestResults needle={needle} onOpen={openRequest} onAll={() => { navigate('/requests'); close() }} />}
      </div>
     </div>
     <SlashTip target={slashHint} />
    </Pane>
  )
}
