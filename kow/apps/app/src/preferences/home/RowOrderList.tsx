import { useId, useLayoutEffect, useRef, useState, type ComponentProps, type KeyboardEvent, type MouseEvent } from 'react'
import { flushSync } from 'react-dom'
import { DisclosureChevronIcon, ErrorPanel, MenuIcon, SPRING, SkeletonBar, glide, glideAt, scrollBehavior, stopGlide, useDebounced, useHandleDrag } from '@kow/shared'
import { useHomeLayout } from '../../home/layout'
import { moveRow, orderRows, type RowKey } from '../../home/rowOrder'
import { useEmptyRows, useHomeRowList, type NamedRow } from './homeRows'
import './RowOrderList.css'

/** How long the screen reader has to say what has the focus, before it hears where the row is now (ms). */
const SAY_AFTER_MS = 500
/** A click this soon after the last one (ms), and this near to it (px), belongs to the same run of clicks. */
const RUN_MS = 1000
const RUN_NEAR = 4
const KINDS: Partial<Record<NamedRow['kind'], string>> = { collection: 'Collection', library: 'Library' }
/** How far past the first and the last place a held row can go (px of the page). */
const SLACK = 12
const move = ([y = 0]: number[]): Keyframe => ({ translate: `0px ${y}px` })
const zoomOf = (el: HTMLElement) => el.currentCSSZoom ?? 1

/** Home's rows in the person's own order, under Row order while Custom is chosen. */
export function RowOrderList() {
  const [{ rowOrder }] = useHomeLayout()
  return rowOrder === 'custom' ? <CustomRows /> : null
}

function CustomRows() {
  const { all, custom, standard, change, pending, failed } = useHomeRowList()
  const empty = useEmptyRows()
  if (failed) return <ErrorPanel error={failed.error} title="Couldn't load your rows" onRetry={() => void failed.refetch()} />
  if (pending) return <div className="ro-list" aria-busy="true">{Array.from({ length: 4 }, (_, i) => <div key={i} className="ro-row"><SkeletonBar width={`${36 - i * 5}%`} /></div>)}</div>
  const keys = all.map((row) => row.key)
  const shown = new Set(custom.map((row) => row.key))
  return (
    <SortableRows
      rows={custom}
      empty={empty}
      onPlace={(key, place) => change((now) => {
        const saved = now.customOrder ?? []
        // Counted from the newest order, so that fast moves add up.
        const from = orderRows(saved, keys).filter((id) => shown.has(id)).indexOf(key)
        return { customOrder: [...moveRow(saved, keys, shown, key, place(from))] }
      })}
      // The order of the rows that show can be the default order while another row is somewhere else: then there is nothing to reset.
      onReset={custom.some((row, i) => row.key !== standard[i]!.key) ? () => change(() => ({ customOrder: [] })) : undefined}
    />
  )
}

/** `room` is how far the other rows step aside for the held one (px of the page). */
interface Drag { key: RowKey; from: number; to: number; room: number }

/** The list. A row moves by its handle (a mouse, a pen or a finger, or the up and down keys) and by its two buttons. The
    held row follows the pointer and the others make room; the order changes once, when the row is let go. */
function SortableRows({ rows, empty, onPlace, onReset }: {
  rows: NamedRow[]
  empty: ReadonlySet<RowKey>
  /** Moves a row. `place` gives its new place from the one it has. */
  onPlace: (key: RowKey, place: (from: number) => number) => void
  onReset?: () => void
}) {
  const list = useRef<HTMLOListElement>(null)
  const [drag, setDrag] = useState<Drag>()
  /** Where the rows are at rest, from the top of the list, and where on the held row the pointer is. Pixels of the page. */
  const rest = useRef<{ tops: number[]; heights: number[]; grab: number }>({ tops: [], heights: [], grab: 0 })
  const run = useRef<{ key: RowKey; by: 1 | -1; x: number; y: number; at: number }>(undefined)
  const [said, setSaid] = useState<{ text: string }>()
  const say = useDebounced(said, SAY_AFTER_MS)

  const rowEls = () => [...(list.current?.children ?? [])] as HTMLElement[]
  const rowEl = (key: RowKey) => rowEls().find((el) => el.dataset.row === key)

  /** Changes the order, and lets every row travel from where it is on the screen to its new place. */
  const rearrange = (commit: () => void, held?: RowKey) => {
    const focused = document.activeElement
    const before = new Map(rowEls().map((el) => [el.dataset.row, { top: el.getBoundingClientRect().top, speed: glideAt(el, 1).speed }]))
    for (const el of rowEls()) stopGlide(el)
    flushSync(commit)
    for (const el of rowEls()) {
      el.style.translate = ''
      const was = before.get(el.dataset.row)
      if (!was) continue
      const away = (was.top - el.getBoundingClientRect().top) / zoomOf(el)
      if (Math.abs(away) < 0.5) continue
      const mine = el.dataset.row === held
      const flight = glide(el, { from: [away], speed: was.speed, spring: mine ? SPRING.settle : SPRING.travel, frame: move })
      if (!mine || !flight) continue
      // It stays over the others until it lands.
      el.dataset.settling = ''
      const land = () => { delete el.dataset.settling }
      flight.addEventListener('finish', land)
      flight.addEventListener('cancel', land)
    }
    // The browser drops the focus of an element that moves in the page.
    if (focused instanceof HTMLElement && focused.isConnected && document.activeElement !== focused) focused.focus({ preventScroll: true })
  }

  const placeIn = (key: RowKey) => rowEls().findIndex((el) => el.dataset.row === key)
  const tell = (row: NamedRow) => setSaid({ text: `${row.name}: place ${placeIn(row.key) + 1} of ${rows.length}.` })

  const step = (row: NamedRow, by: 1 | -1) => {
    const from = placeIn(row.key)
    if (from + by < 0 || from + by >= rows.length) return
    rearrange(() => onPlace(row.key, (at) => at + by))
    rowEl(row.key)?.scrollIntoView?.({ block: 'nearest', behavior: scrollBehavior() })
    tell(row)
  }

  /** A click on a button. The keyboard (`detail` 0) begins no run: the focus goes with the row. */
  const press = ({ detail, clientX: x, clientY: y, timeStamp: at }: MouseEvent, row: NamedRow, by: 1 | -1) => {
    run.current = detail > 0 ? { key: row.key, by, x, y, at } : undefined
    step(row, by)
  }
  /** A row leaves the pointer when it moves. A run of clicks on one spot still moves the row it began with: not the row that
      is there then, and also while no button is there. */
  const pressAgain = (event: MouseEvent) => {
    const last = run.current
    if (!last || event.detail === 0 || event.timeStamp - last.at > RUN_MS || Math.hypot(event.clientX - last.x, event.clientY - last.y) > RUN_NEAR) return
    const row = rows.find((one) => one.key === last.key)
    if (!row) return
    event.stopPropagation()
    last.at = event.timeStamp
    step(row, last.by)
  }

  /** Where the held row is for a pointer at `y`: how far it is from its place, and the place it asks for. */
  const aim = (from: number, y: number) => {
    const box = list.current!
    const { tops, heights, grab } = rest.current
    const last = tops.length - 1
    const top = Math.max(tops[0]! - SLACK, Math.min(tops[last]! + heights[last]! - heights[from]! + SLACK, (y - box.getBoundingClientRect().top) / zoomOf(box) - box.clientTop - grab))
    // Another row makes room when the edge of the held one passes its middle.
    const middle = (i: number) => tops[i]! + heights[i]! / 2
    let to = from
    while (to > 0 && top < middle(to - 1)) to--
    while (to < last && top + heights[from]! > middle(to + 1)) to++
    return { away: top - tops[from]!, to }
  }

  const { held, handle } = useHandleDrag<RowKey>({
    list: () => list.current,
    onStart: (key, at) => {
      const els = rowEls()
      for (const el of els) stopGlide(el)
      const from = placeIn(key)
      const el = els[from]!
      const tops = els.map((e) => e.offsetTop)
      const heights = els.map((e) => e.offsetHeight)
      rest.current = { tops, heights, grab: (at.y - el.getBoundingClientRect().top) / zoomOf(el) }
      setDrag({ key, from, to: from, room: heights[from]! + (tops.length > 1 ? tops[1]! - tops[0]! - heights[0]! : 0) })
    },
    onMove: (key, at) => {
      const el = rowEl(key)
      if (!el || !drag) return
      const { away, to } = aim(drag.from, at.y)
      el.style.translate = `0px ${away}px`
      if (to !== drag.to) setDrag({ ...drag, to })
    },
    onEnd: (key, at, dropped) => {
      const to = dropped && drag ? aim(drag.from, at.y).to : undefined
      rearrange(() => {
        setDrag(undefined)
        if (to !== undefined && to !== drag?.from) onPlace(key, () => to)
      }, key)
      const row = rows.find((r) => r.key === key)
      if (row) tell(row)
    },
  })

  // A row that comes or goes while one is held (another tab turned Continue watching off) ends the places the drag counts with.
  const shape = rows.map((row) => row.key).join()
  const drawn = useRef(shape)
  useLayoutEffect(() => {
    if (drawn.current === shape) return
    drawn.current = shape
    const els = [...(list.current?.children ?? [])] as HTMLElement[]
    rest.current = { ...rest.current, tops: els.map((e) => e.offsetTop), heights: els.map((e) => e.offsetHeight) }
    setDrag((now) => {
      const at = now ? els.findIndex((el) => el.dataset.row === now.key) : -1
      return now && at >= 0 ? { ...now, from: at, to: at } : undefined
    })
  }, [shape])

  const aside = (i: number) => {
    if (!drag || i === drag.from) return undefined
    if (i > drag.from && i <= drag.to) return `0px ${-drag.room}px`
    if (i < drag.from && i >= drag.to) return `0px ${drag.room}px`
    return undefined
  }

  const keys = (event: KeyboardEvent, row: NamedRow) => {
    const by = event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0
    if (by === 0 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    event.preventDefault()
    if (held === undefined) step(row, by)
  }

  return (
    <div className="ro">
      <ol ref={list} className="ro-list" aria-label="Order of the rows on Home" data-dragging={drag ? '' : undefined} onClickCapture={pressAgain}>
        {rows.map((row, i) => (
          <Row key={row.key} row={row} shift={aside(i)} held={drag?.key === row.key} first={i === 0} last={i === rows.length - 1} empty={empty.has(row.key)}
            handle={{ ...handle(row.key), onKeyDown: (event: KeyboardEvent) => keys(event, row) }} onStep={(event, by) => press(event, row, by)} />
        ))}
      </ol>
      {onReset && <button type="button" className="btn ro-reset" onClick={() => {
        rearrange(onReset)
        list.current?.querySelector<HTMLElement>('.ro-handle')?.focus({ preventScroll: true })
        setSaid({ text: 'The rows are in the default order.' })
      }}>Reset order</button>}
      <p className="ro-said" role="status">{say?.text}</p>
    </div>
  )
}

function Row({ row, held, shift, first, last, empty, handle, onStep }: {
  row: NamedRow
  held: boolean
  shift?: string
  first: boolean
  last: boolean
  empty: boolean
  handle: ComponentProps<'button'>
  onStep: (event: MouseEvent, by: 1 | -1) => void
}) {
  const about = useId()
  const kind = row.library ? `Collection in ${row.library}` : KINDS[row.kind]
  const note = [kind, empty && 'No titles now, so Home hides it'].filter(Boolean).join(' · ')
  return (
    <li className="ro-row" data-row={row.key} data-held={held || undefined} style={{ translate: shift }}>
      <button type="button" className="icon-btn ro-handle" aria-label={`Move ${row.name}`} aria-describedby={note ? about : undefined} aria-keyshortcuts="ArrowUp ArrowDown" {...handle}><MenuIcon /></button>
      <span className="ro-text">
        <span className="ro-name">{row.name}</span>
        {note && <span className="ro-note" id={about}>{note}</span>}
      </span>
      {/* At an end the button stays, so that the focus does. */}
      <button type="button" className="icon-btn ro-step" aria-label={`Move ${row.name} up`} aria-disabled={first} onClick={(event) => onStep(event, -1)}><DisclosureChevronIcon /></button>
      <button type="button" className="icon-btn ro-step" data-down aria-label={`Move ${row.name} down`} aria-disabled={last} onClick={(event) => onStep(event, 1)}><DisclosureChevronIcon /></button>
    </li>
  )
}
