// A timeline of a part of an episode, made of pictures of the video, to set the edges of an intro or credits by dragging
// them. The times kownip found by itself lie on it as fixed marks, and the times being set have an edge to drag at each
// end. Moving the pointer over it, or dragging an edge, shows the picture at that time.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react'
import { AddIcon, MinusIcon, ResetIcon } from '@kow/shared'
import { FRAME_H, FRAME_W, framesUrl, type SegmentKind } from '../queries/segments'
import { clockOf, type TimeWindow } from '../segments'

/** Times in ms. An `end` at the length of the file is its end. */
export interface Range { start: number; end: number }
export interface TrackMark extends Range { label: string }

/** The least the two edges stay apart. */
const MIN_MS = 1000
/** The track is this many times the width of the dialog. */
const ZOOMS = [1, 2, 4, 8, 16, 32, 64] as const
/** What shows at first: an intro is readable at this many ms across. */
const FIRST_VIEW_MS = 180_000
const TICKS_MS = [1_000, 2_000, 5_000, 10_000, 30_000, 60_000, 120_000, 300_000]
/** Pictures across the dialog's width. A zoom adds pictures, so a picture keeps its size and its 16:9 shape. */
const BASE_TILES = 8
/** Pictures read in one request. Only the parts of the track that show (and one view on each side) are read. */
const CHUNK_TILES = 32
/** A length for a clip's title: `23 s`, or `1:30` from two minutes. */
const lengthText = (ms: number) => (ms < 120_000 ? `${Math.round(ms / 1000)} s` : clockOf(ms))

const clamp = (v: number, low: number, high: number) => Math.min(Math.max(v, low), high)

/** One edge moved to `to`. The edges keep their order and stay in the part that shows. */
export function moveEdge(range: Range, edge: keyof Range, to: number, window: TimeWindow): Range {
  const last = window.start_ms + window.len_ms
  return edge === 'start'
    ? { ...range, start: clamp(to, window.start_ms, Math.max(window.start_ms, range.end - MIN_MS)) }
    : { ...range, end: clamp(to, Math.min(last, range.start + MIN_MS), last) }
}

/** A read strip: the picture of tile `n` is the one at `start + n * tileMs`. */
interface Loaded { start: number; tileMs: number; count: number; url: string }

/** `count` pictures from `start`, side by side. They show when the strip has come. */
function Chunk({ fileId, start, count, tileMs, place, onLoaded, onFailed }: {
  fileId: string; start: number; count: number; tileMs: number
  /** Where it lies on the track, in percent. */
  place: Pick<CSSProperties, 'left' | 'width'>
  onLoaded: (loaded: Loaded) => void
  onFailed: () => void
}) {
  const [ready, setReady] = useState(false)
  const url = framesUrl(fileId, { start_ms: Math.round(start), len_ms: Math.round(count * tileMs) }, count)
  useEffect(() => {
    const image = new Image()
    image.onload = () => { setReady(true); onLoaded({ start, tileMs, count, url }) }
    image.onerror = onFailed
    image.src = url
    return () => { image.onload = null; image.onerror = null }
  }, [url, start, tileMs, count, onLoaded, onFailed])
  if (!ready) return null
  return (
    <div className="sgt-chunk" aria-hidden="true" style={place} data-start={Math.round(start)}>
      {Array.from({ length: count }, (_, n) => (
        <i key={n} style={{ backgroundImage: `url("${url}")`, backgroundSize: `${count * 100}% 100%`, backgroundPosition: count > 1 ? `${(n / (count - 1)) * 100}% 0` : '0 0' }} />
      ))}
    </div>
  )
}

export function SegmentsTrack({ kind, title, fileId, window, durationMs, marks, range, onChange }: {
  kind: SegmentKind
  /** What the clip is called. */
  title: string
  fileId: string
  /** The part of the file that shows. */
  window: TimeWindow
  durationMs: number
  /** What kownip found. */
  marks: readonly TrackMark[]
  /** The times being set. Without them only the marks show. */
  range?: Range
  onChange: (range: Range) => void
}) {
  const track = useRef<HTMLDivElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const root = useRef<HTMLDivElement>(null)
  const [zoom, setZoom] = useState<number>(() => ZOOMS.findLast((z) => z === 1 || window.len_ms / z >= FIRST_VIEW_MS) ?? 1)
  const at = (ms: number) => clamp(((ms - window.start_ms) / window.len_ms) * 100, 0, 100)
  const span = (r: Range) => ({ left: `${at(r.start)}%`, width: `${at(r.end) - at(r.start)}%` })

  // The middle of the view as a share of the track. A zoom keeps it. At first it is the times in hand.
  const first = range ?? marks[0]
  const [center, setCenter] = useState(() => (first ? at((first.start + first.end) / 2) / 100 : window.start_ms === 0 ? 0 : 1))
  const middle = useRef(center)
  const placed = useRef(false)
  const zoomed = useRef(zoom)
  useLayoutEffect(() => {
    zoomed.current = zoom
    const el = scroller.current
    if (!el) return
    placed.current = false
    el.scrollLeft = middle.current * el.scrollWidth - el.clientWidth / 2
    placed.current = true
  }, [zoom])

  // Zoom around a point of the screen: the time under it stays under it.
  // Ctrl (or Cmd) and the wheel, or a pinch on a trackpad (it comes as the wheel with Ctrl), and two fingers on a touch screen.
  useEffect(() => {
    const el = scroller.current
    if (!el) return
    const zoomAt = (by: 1 | -1, clientX: number) => {
      const now = zoomed.current
      const next = ZOOMS[ZOOMS.findIndex((z) => z === now) + by]
      const box = track.current?.getBoundingClientRect()
      if (!next || !box) return
      const frac = clamp((clientX - box.left) / box.width, 0, 1)
      middle.current = frac + (el.clientWidth / 2 - (clientX - el.getBoundingClientRect().left)) / (box.width * (next / now))
      setZoom(next)
    }
    let turned = 0
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      turned += e.deltaY
      if (Math.abs(turned) < 40) return
      zoomAt(turned < 0 ? 1 : -1, e.clientX)
      turned = 0
    }
    // Each time the fingers are 1.4 times as far apart (or as near) as they were, the zoom goes one step.
    const fingers = new Map<number, { x: number; y: number }>()
    let base = 0
    const apart = () => { const [a, b] = [...fingers.values()]; return Math.hypot(a!.x - b!.x, a!.y - b!.y) }
    const down = (e: globalThis.PointerEvent) => {
      if (e.pointerType !== 'touch' || (e.target instanceof Element && e.target.closest('.sgt-edge'))) return
      fingers.set(e.pointerId, { x: e.clientX, y: e.clientY })
      base = fingers.size === 2 ? apart() : 0
    }
    const move = (e: globalThis.PointerEvent) => {
      if (!fingers.has(e.pointerId)) return
      fingers.set(e.pointerId, { x: e.clientX, y: e.clientY })
      if (fingers.size !== 2 || base === 0) return
      const ratio = apart() / base
      if (ratio < 1.4 && ratio > 1 / 1.4) return
      const [a, b] = [...fingers.values()]
      zoomAt(ratio > 1 ? 1 : -1, (a!.x + b!.x) / 2)
      base = apart()
    }
    const up = (e: globalThis.PointerEvent) => { fingers.delete(e.pointerId); base = 0 }
    el.addEventListener('wheel', wheel, { passive: false })
    el.addEventListener('pointerdown', down)
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
    return () => {
      el.removeEventListener('wheel', wheel)
      el.removeEventListener('pointerdown', down)
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
    }
  }, [])

  // On a phone the dialog is a sheet that a finger drags down. Not from here: the finger moves an edge or the view.
  useEffect(() => {
    const el = track.current
    const keep = (e: TouchEvent) => e.stopPropagation()
    el?.addEventListener('touchstart', keep, { passive: true })
    return () => el?.removeEventListener('touchstart', keep)
  }, [])

  // The pictures: tiles of a fixed time, read in chunks, only where the view is (and one view on each side).
  const tileMs = window.len_ms / (BASE_TILES * zoom)
  const chunkMs = CHUNK_TILES * tileMs
  const reach = 1.5 / zoom
  const chunks: { start: number; count: number }[] = []
  for (let j = Math.max(0, Math.floor(((center - reach) * window.len_ms) / chunkMs)); j <= Math.floor(((center + reach) * window.len_ms) / chunkMs); j++) {
    const offset = j * chunkMs
    if (offset >= window.len_ms) break
    chunks.push({ start: window.start_ms + offset, count: Math.min(CHUNK_TILES, Math.ceil((window.len_ms - offset) / tileMs - 1e-6)) })
  }
  const [loaded, setLoaded] = useState<Loaded[]>([])
  const [failed, setFailed] = useState(false)
  const onLoaded = useCallback((l: Loaded) => { setFailed(false); setLoaded((all) => [...all.filter((a) => a.url !== l.url), l]) }, [])
  const onFailed = useCallback(() => setFailed(true), [])

  // The picture under the pointer or the dragged edge: its time, and where it hangs (px from the left of the dialog's content).
  const [peek, setPeek] = useState<{ ms: number; left: number; bottom: number }>()
  const peeked = peek && loaded.find((l) => Math.abs(l.tileMs - tileMs) < 1 && peek.ms >= l.start && peek.ms < l.start + l.count * l.tileMs)

  const drag = useRef<{ edge: keyof Range; offset: number } | null>(null)
  const timeAt = (clientX: number) => {
    const box = track.current!.getBoundingClientRect()
    return window.start_ms + ((clientX - box.left) / box.width) * window.len_ms
  }
  const look = (ms: number, clientX: number) => {
    const box = root.current?.getBoundingClientRect()
    const line = track.current?.querySelector('.sgt-line')?.getBoundingClientRect()
    // It hangs just above the pictures, over the ruler.
    if (box && line) setPeek({ ms: clamp(ms, window.start_ms, window.start_ms + window.len_ms - 1), left: clamp(clientX - box.left - FRAME_W / 2, 0, box.width - FRAME_W), bottom: box.bottom - line.top + 4 })
  }
  const grab = (edge: keyof Range) => (e: PointerEvent<HTMLElement>) => {
    if (!range || e.button !== 0) return
    e.currentTarget.setPointerCapture(e.pointerId)
    drag.current = { edge, offset: range[edge] - timeAt(e.clientX) }
    look(timeAt(e.clientX), e.clientX)
  }
  const pull = (e: PointerEvent<HTMLElement>) => {
    if (!range || !drag.current) return
    // Whole seconds, then tenths, then hundredths, as the zoom makes a finer step wide enough to aim at.
    const msPerPx = window.len_ms / track.current!.getBoundingClientRect().width
    const unit = msPerPx < 15 ? 10 : msPerPx < 100 ? 100 : 1000
    const to = timeAt(e.clientX) + drag.current.offset
    const ends = window.start_ms + window.len_ms
    const moved = moveEdge(range, drag.current.edge, to >= ends - unit / 2 ? ends : Math.round(to / unit) * unit, window)
    onChange(moved)
    look(moved[drag.current.edge], e.clientX)
  }
  const drop = () => { drag.current = null; setPeek(undefined) }
  const hover = (e: PointerEvent<HTMLElement>) => {
    if (!drag.current && e.pointerType === 'mouse') look(timeAt(e.clientX), e.clientX)
  }
  const nudge = (edge: keyof Range) => (e: KeyboardEvent) => {
    const way = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[e.key]
    if (!range || !way) return
    e.preventDefault()
    // A finer step once zoomed in; Shift is ten times that.
    const fine = zoom >= 32 ? 10 : zoom >= 8 ? 100 : 1000
    onChange(moveEdge(range, edge, range[edge] + way * fine * (e.shiftKey ? 10 : 1), window))
  }

  const shown = window.len_ms / zoom
  const every = TICKS_MS.find((t) => shown / t <= 6) ?? TICKS_MS.at(-1)!
  const ticks: number[] = []
  for (let t = Math.ceil(window.start_ms / every) * every; t < window.start_ms + window.len_ms; t += every) ticks.push(t)
  // The whole part at a glance, for finding the way once zoomed in: a click or a drag on it moves the view.
  const jump = (e: PointerEvent<HTMLElement>) => {
    const el = scroller.current
    if (!el) return
    const box = e.currentTarget.getBoundingClientRect()
    el.scrollLeft = clamp((e.clientX - box.left) / box.width, 0, 1) * el.scrollWidth - el.clientWidth / 2
  }
  const step = (by: number) => {
    const next = ZOOMS[ZOOMS.findIndex((z) => z === zoom) + by]
    if (next) setZoom(next)
  }
  const slots = BASE_TILES * zoom

  return (
    <div className="sgt" data-kind={kind} ref={root}>
      {zoom > 1 && (
        <div className="sgt-overview" aria-hidden="true" onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); jump(e) }}
          onPointerMove={(e) => { if (e.buttons) jump(e) }}>
          {marks.map((m, i) => <i key={i} className="sgt-ov-mark" style={span(m)} />)}
          {range && <i className="sgt-ov-range" style={span(range)} />}
          <i className="sgt-ov-view" style={{ left: `${clamp(center - 0.5 / zoom, 0, 1 - 1 / zoom) * 100}%`, width: `${100 / zoom}%` }} />
        </div>
      )}
      <div className="sgt-scroll" data-material="well" ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget
          if (!placed.current) return
          middle.current = (el.scrollLeft + el.clientWidth / 2) / el.scrollWidth
          setCenter(middle.current)
        }}>
        <div className="sgt-track" ref={track} style={{ width: `${zoom * 100}%` }} onPointerMove={hover} onPointerLeave={() => { if (!drag.current) setPeek(undefined) }}>
          <div className="sgt-ticks" aria-hidden="true">
            {ticks.map((t) => <span key={t} style={{ left: `${at(t)}%` }}>{clockOf(t)}</span>)}
          </div>
          {marks.length > 0 && (
            <div className="sgt-marks" aria-hidden="true">
              {marks.map((m, i) => <div key={i}><i style={span(m)} /><span style={{ left: `${at(m.start)}%` }}>{m.label}</span></div>)}
            </div>
          )}
          <div className="sgt-stage">
            {/* The line is as tall as one picture is: the pictures are 16:9 and there are BASE_TILES of them across the dialog. */}
            <div className="sgt-line" style={{ aspectRatio: `${slots * 16} / 9`, '--slots': slots } as CSSProperties}>
              {chunks.map((c) => (
                <Chunk key={`${tileMs}:${c.start}`} fileId={fileId} start={c.start} count={c.count} tileMs={tileMs}
                  place={{ left: `${at(c.start)}%`, width: `${((c.count * tileMs) / window.len_ms) * 100}%` }} onLoaded={onLoaded} onFailed={onFailed} />
              ))}
              {marks.map((m, i) => <i key={i} className="sgt-mark" aria-hidden="true" style={span(m)} />)}
              {/* What is outside the times is dimmed, as in a video editor. */}
              {range && <><i className="sgt-dim" aria-hidden="true" style={{ left: 0, width: `${at(range.start)}%` }} /><i className="sgt-dim" aria-hidden="true" style={{ left: `${at(range.end)}%`, right: 0 }} /></>}
            </div>
            {/* The times are a clip: a title bar over the pictures, a frame around them, and a handle at each end that trims it. */}
            {range && (
              <>
                <div className="sgt-clip" aria-hidden="true" style={span(range)}><span>{title} · {lengthText(range.end - range.start)}</span></div>
                {(['start', 'end'] as const).map((edge) => (
                  <button key={edge} type="button" className="sgt-edge" data-edge={edge} role="slider" style={{ left: `${at(range[edge])}%` }}
                    aria-label={edge === 'start' ? 'Start' : 'End'} aria-orientation="horizontal"
                    aria-valuemin={Math.round(window.start_ms / 1000)} aria-valuemax={Math.round((window.start_ms + window.len_ms) / 1000)}
                    aria-valuenow={Math.round(range[edge] / 1000)} aria-valuetext={range[edge] >= durationMs ? 'The end' : clockOf(range[edge])}
                    onPointerDown={grab(edge)} onPointerMove={pull} onPointerUp={drop} onPointerCancel={drop} onKeyDown={nudge(edge)}><i aria-hidden="true" /></button>
                ))}
              </>
            )}
          </div>
        </div>
      </div>
      {failed && loaded.length === 0 && <p className="sgt-missing" role="status">The pictures could not be read. You can still set the times.</p>}
      {peek && peeked && (
        <div className="sgt-peek" aria-hidden="true" style={{
          left: peek.left,
          bottom: peek.bottom,
          backgroundImage: `url("${peeked.url}")`,
          backgroundSize: `${peeked.count * FRAME_W}px ${FRAME_H}px`,
          backgroundPosition: `-${clamp(Math.floor((peek.ms - peeked.start) / peeked.tileMs), 0, peeked.count - 1) * FRAME_W}px 0`,
        }}><span>{clockOf(peek.ms)}</span></div>
      )}
      <div className="sgt-foot">
        <ul className="sgt-key">
          {range && <li data-key="range">Your Times</li>}
          {marks.length > 0 && <li data-key="mark">Found By kownip</li>}
        </ul>
        <div className="sgt-zoomer" role="group" aria-label="Zoom" title="Ctrl + scroll, or pinch, to zoom">
          <button type="button" className="icon-btn" aria-label="Zoom Out" disabled={zoom === ZOOMS[0]} onClick={() => step(-1)}><MinusIcon /></button>
          <span className="sgt-zoom" aria-live="polite">{zoom}×</span>
          <button type="button" className="icon-btn" aria-label="Zoom in" disabled={zoom === ZOOMS.at(-1)} onClick={() => step(1)}><AddIcon /></button>
          <button type="button" className="icon-btn" aria-label="Reset Zoom" title="Reset Zoom" disabled={zoom === 1} onClick={() => setZoom(1)}><ResetIcon /></button>
        </div>
      </div>
    </div>
  )
}
