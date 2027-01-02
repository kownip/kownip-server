/* A column-driven table: sorting, column resizing and column visibility live here so every page
   gets the same behaviour from a column list and a prefs key. Rows can report selection and open
   actions, but the page decides what those mean, which keeps this file free of page code. */

/* eslint-disable jsx-a11y/no-noninteractive-tabindex, jsx-a11y/no-noninteractive-element-interactions --
   a focusable role="separator" is an ARIA window splitter, and a selectable table row is a standard
   grid affordance; both need keys and focus even though the elements are not natively interactive. */

import { RAIL_BAR_QUERY, RAIL_QUERY, SkeletonBar, usePhoneLayout } from '@kow/shared'
import {
  Fragment,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react'
import { WIDE_TABLE } from '../hooks/useWideTable'
import { Pagination } from './Pagination'
import { MIN_RESIZE, columnWidths, heldWidths } from './columnWidths'
import './DataTable.css'
import type { TablePrefsController } from './tablePrefs'

export type SortDir = 'asc' | 'desc'

export interface DataTableColumn<Row, Id extends string = string> {
  id: Id
  header: string
  /** Tooltip on the header cell (for example "moss does not report size yet"). */
  headerTitle?: string
  numeric?: boolean
  /** Starting width in px; also what the double-click reset restores. Omit to take the slack. */
  defaultWidth?: number
  minWidth?: number
  /** false for Library and Actions: the column cannot be hidden. Default true. */
  hideable?: boolean
  /** Hidden until the user turns it on. Default false. */
  defaultHidden?: boolean
  /** Value used for sorting; undefined sorts last in both directions. Omit for no sorting. */
  sortValue?: (row: Row) => number | string | undefined
  render: (row: Row) => ReactNode
  /** Extra class on the td, so page-specific cell classes keep working. */
  cellClassName?: string
  /** Tooltip on the td (for example the full timestamp behind a relative one). */
  cellTitle?: (row: Row) => string | undefined
  /** data-label for the narrow card layout. Defaults to header; false omits the attribute. */
  label?: string | false
  /** Hide the header text visually; the accessible name is still `header`. */
  headerHidden?: boolean
  /** false for the actions column: no resize handle. Default true. */
  resizable?: boolean
  /** Keep this column at the table's edge while the other columns scroll behind it. */
  pinned?: 'right'
}

export interface DataTableProps<Row, Id extends string = string> {
  rows: Row[]
  columns: DataTableColumn<Row, Id>[]
  /** On a phone the table stays a table, with these few columns and short rows, in place of the cards: for a long list
      where a tap on a row (`onRowOpen`) shows the rest. Use `PhoneCell` for the main column. `className` does not apply
      there: it styles the cells of `columns`. */
  phoneColumns?: DataTableColumn<Row, Id>[]
  rowKey: (row: Row) => string
  /** Accessible name for the table. */
  label: string
  initialSort?: { id: Id; dir: SortDir }
  /** Let the page own the sort (several tables sharing one choice, as grouped rows do). The table still sorts its own
      rows; a click on a header reports the new sort here. Omit it and the table keeps the sort itself. */
  sort?: { id: Id; dir: SortDir }
  onSortChange?: (sort: { id: Id; dir: SortDir }) => void
  /** The rows arrive already in the order of `sort` (the server sorted them): the table shows the sort arrow and reports
      clicks, but does not reorder the rows itself. */
  sortedByServer?: boolean
  /** Persisted widths and hidden columns. The page owns the instance (see tablePrefs). */
  prefs: TablePrefsController
  /** Optional selection: click/Space reports, Enter opens. Omit and rows are not interactive. */
  selectedIds?: ReadonlySet<string>
  onRowSelect?: (id: string, modifiers: { shift: boolean; meta: boolean; ctrl: boolean }) => void
  onRowOpen?: (id: string) => void
  onRowDoubleClick?: (id: string) => void
  /** Touch: pressing and holding a row reports it here; the page enters select mode (taps then toggle). */
  onRowLongPress?: (id: string) => void
  /** The page is in select mode, even with nothing selected. */
  selecting?: boolean
  /**
   * A plain click opens the row (`onRowOpen`) instead of selecting it, at every width, unless select
   * mode is on: then a click selects and a shift-click ranges. Enter always opens.
   */
  plainClickOpens?: boolean
  /** Show this many rows at a time, with a pager below. Rows are sorted first and paged after, so a sort spans every page.
      Omit to show them all. */
  pageSize?: number
  /** In place of pages: this many rows, and under them Show More with how many are left. Each press shows as many again. What stands
      under the table stays in reach. */
  firstRows?: number
  /** Let the page own which page is showing (0-based), for controls outside the table, and hear how many there are. */
  /** Controls beside the pager, e.g. a page-size menu. Shown even when everything fits on one page. */
  pagerExtra?: ReactNode
  page?: number
  /** The server cuts the pages and `rows` is one of them: its number, so that a turn slides. The page draws the pager. */
  serverPage?: number
  onPageChange?: (page: number) => void
  onPagesChange?: (pages: number) => void
  /** Reports the visible row keys in the order shown, after sorting. Used for shift ranges. */
  onOrderChange?: (ids: string[]) => void
  loading?: boolean
  loadingRows?: number
  rowClassName?: (row: Row) => string | undefined
  /** Extra class on the table, for the page's own cell styling. */
  className?: string
  /**
   * The widths a person dragged shrink to fit the container too, like the default ones (see columnWidths.ts). The
   * stored values do not change. Without it, a column someone made wider keeps its width and the table scrolls.
   */
  fit?: boolean
  /** A second line under a row, for a row whose id is in `expandedIds`: the page draws it, the table lays it across every
      column. The row gets `aria-expanded`; the page decides what opens it (`onRowOpen`). */
  renderDetail?: (row: Row) => ReactNode
  expandedIds?: ReadonlySet<string>
}

/** The main cell of a `phoneColumns` row: the name with an optional short tag that is never cut (an episode number), then
    one faint line. Each line is cut short at the column's end. */
export function PhoneCell({ name, tag, children }: { name: string; tag?: ReactNode; children?: ReactNode }) {
  return (
    <>
      <span className="dt-phone-name"><span className="dt-phone-text">{name}</span>{tag && <span className="dt-phone-tag">{tag}</span>}</span>
      <span className="dt-phone-sub">{children}</span>
    </>
  )
}

const HOLD_MS = 450
const HOLD_SLOP = 8
const MAX_RESIZE = 2000
/** How far before the pinned column the scrolling cells start to fade out. */
const EDGE_FADE = 56

interface DragState {
  id: string
  startX: number
  startWidth: number
  width: number
  /** Screen px for one CSS px: the page is zoomed on a wide window, and the pointer moves in screen px. */
  scale: number
  /** The width each other column had when the drag began. It keeps it for the drag, so the edge follows the pointer. On
      release the widths are worked out again: only the dragged column's is saved. */
  others: ReadonlyMap<string, number>
}

export function DataTable<Row, Id extends string = string>({
  rows,
  columns: allColumns,
  phoneColumns,
  rowKey,
  label,
  initialSort,
  sort: controlledSort,
  onSortChange,
  sortedByServer = false,
  prefs,
  selectedIds,
  onRowSelect,
  onRowOpen,
  onRowDoubleClick,
  onRowLongPress,
  selecting = false,
  plainClickOpens = false,
  pageSize: pageSizeProp,
  firstRows,
  pagerExtra,
  page: controlledPage,
  serverPage,
  onPageChange,
  onPagesChange,
  onOrderChange,
  loading = false,
  loadingRows = 3,
  rowClassName,
  className,
  fit = false,
  renderDetail,
  expandedIds,
}: DataTableProps<Row, Id>) {
  // A phone shows ten rows a page, unless the page offers its own page-size choice (then that choice holds).
  const phone = usePhoneLayout()
  const compact = phone && phoneColumns !== undefined
  const columns = compact ? phoneColumns : allColumns
  const pageSize = phone && pageSizeProp && !pagerExtra ? Math.min(pageSizeProp, 10) : pageSizeProp
  const [ownSort, setOwnSort] = useState<{ id: Id; dir: SortDir } | undefined>(() => initialSort)
  const sort = controlledSort ?? ownSort
  const setSort = (next: { id: Id; dir: SortDir }) => { setOwnSort(next); onSortChange?.(next) }
  // The starting order is not a choice the user made, so it gets no arrow. `chosenSort` records the
  // column someone clicked; a fallback sort after hiding that column stays arrowless.
  const [chosenSort, setChosenSort] = useState<Id | undefined>()
  const [drag, setDrag] = useState<DragState | null>(null)
  const dragRef = useRef<DragState | null>(null)
  const scroll = useRef<HTMLDivElement>(null)
  const [containerWidth, setContainerWidth] = useState(0)

  // The table only needs a horizontal scrollbar when the columns outgrow their wrapper, so the
  // wrapper's own width is the one measurement this component needs. The observer's first callback
  // arrives with the layout, before paint.
  useLayoutEffect(() => {
    const element = scroll.current
    const Observer = typeof ResizeObserver === 'undefined' ? undefined : ResizeObserver
    if (!element || !Observer) return
    const observer = new Observer((entries) => {
      const width = entries[0]?.contentRect.width
      // Floor: a rounded-up width would make a full table overflow its wrapper by a fraction of a
      // pixel and grow a scrollbar the user did not ask for.
      if (width !== undefined) setContainerWidth(Math.floor(width))
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const hidden = new Set<string>()
  for (const column of columns) {
    // A required column cannot be hidden by stored preferences either; the menu has no control
    // that would bring it back.
    if (column.hideable !== false && prefs.isHidden(column.id)) hidden.add(column.id)
  }
  const visible = columns.filter((column) => !hidden.has(column.id))
  const sortable = new Set<string>()
  for (const column of visible) {
    if (column.sortValue) sortable.add(column.id)
  }

  // If the chosen column is gone, fall back to the page's starting sort, then to no sort.
  const effectiveSort =
    sort && sortable.has(sort.id)
      ? sort
      : initialSort && sortable.has(initialSort.id)
        ? initialSort
        : undefined
  const sortId = effectiveSort?.id
  const sortDir = effectiveSort?.dir

  const ordered = useMemo(() => {
    if (!sortId || sortedByServer) return rows
    const column = columns.find((entry) => entry.id === sortId)
    const value = column?.sortValue
    if (!value) return rows
    const dir = sortDir === 'asc' ? 1 : -1
    return rows.toSorted((a, b) => {
      const av = value(a)
      const bv = value(b)
      if (av === undefined && bv === undefined) return 0
      if (av === undefined) return 1
      if (bv === undefined) return -1
      const cmp = typeof av === 'number' && typeof bv === 'number'
        ? av - bv
        : String(av).localeCompare(String(bv))
      return cmp * dir
    })
  }, [rows, columns, sortId, sortDir, sortedByServer])

  // Paging runs after sorting. A page past the end (rows were removed) shows the last one; a new sort starts again at the first.
  const [ownPage, setOwnPage] = useState(0)
  const page = controlledPage ?? ownPage
  const setPage = (next: number) => { setOwnPage(next); onPageChange?.(next) }
  const pages = pageSize ? Math.max(1, Math.ceil(ordered.length / pageSize)) : 1
  const current = Math.min(page, pages - 1)
  useEffect(() => { onPagesChange?.(pages) }, [pages, onPagesChange])
  // Turning the page slides the new rows in from the side it lies on, whichever control turned it.
  const [turn, setTurn] = useState<{ page: number; size?: number; count: number; way?: 'forward' | 'backward' }>({ page: serverPage ?? current, size: pageSize, count: 0 })
  const turned = serverPage ?? current
  if (turn.page !== turned || turn.size !== pageSize) {
    setTurn(turn.size === pageSize
      ? { page: turned, size: pageSize, count: turn.count + 1, way: turned > turn.page ? 'forward' : 'backward' }
      : { ...turn, page: turned, size: pageSize, way: undefined })
  }
  const [unfolded, setUnfolded] = useState(0)
  const room = firstRows ? firstRows * (unfolded + 1) : ordered.length
  const shownRows = useMemo(() => (pageSize ? ordered.slice(current * pageSize, (current + 1) * pageSize) : ordered.slice(0, room)), [ordered, pageSize, current, room])

  const dragging = drag !== null
  useEffect(() => {
    if (!dragging) return
    document.body.classList.add('dt-resizing')
    return () => document.body.classList.remove('dt-resizing')
  }, [dragging])

  // The page needs the displayed order for a shift range. It is reported as a joined key so the
  // effect runs on a real order change rather than on every array identity.
  const orderKey = shownRows.map((row) => rowKey(row)).join('\u0001')
  useEffect(() => {
    onOrderChange?.(orderKey ? orderKey.split('\u0001') : [])
  }, [orderKey, onOrderChange])

  const toggleSort = (id: Id) => {
    setChosenSort(id)
    setPage(0)
    const active = effectiveSort?.id === id ? effectiveSort : undefined
    setSort(active ? { id, dir: active.dir === 'asc' ? 'desc' : 'asc' } : { id, dir: 'asc' })
  }

  // Widths are explicit so `table-layout: fixed` never has to guess. The rule is in columnWidths.ts.
  const specs = visible.map(({ id, defaultWidth, minWidth, pinned, resizable }) => ({ id, defaultWidth, minWidth, rigid: !!pinned || resizable === false }))
  const { widths, total: tableWidth } = drag
    ? heldWidths(specs.map(({ id }) => [id, id === drag.id ? drag.width : drag.others.get(id) ?? MIN_RESIZE]))
    : columnWidths(specs, prefs.widthOf, containerWidth, fit)

  const widthFor = (column: DataTableColumn<Row, Id>): number | undefined => widths.get(column.id)

  const startResize = (event: ReactPointerEvent<HTMLSpanElement>, column: DataTableColumn<Row, Id>) => {
    if (event.button !== 0) return
    event.preventDefault()
    event.stopPropagation()
    const startWidth = widthFor(column) ?? column.minWidth ?? MIN_RESIZE
    const rendered = event.currentTarget.parentElement?.getBoundingClientRect().width ?? 0
    const next: DragState = { id: column.id, startX: event.clientX, startWidth, width: startWidth, scale: rendered > 0 ? rendered / startWidth : 1, others: widths }
    dragRef.current = next
    setDrag(next)
    event.currentTarget.setPointerCapture?.(event.pointerId)
  }

  const moveResize = (event: ReactPointerEvent<HTMLSpanElement>, column: DataTableColumn<Row, Id>) => {
    const current = dragRef.current
    if (!current || current.id !== column.id) return
    const min = column.minWidth ?? MIN_RESIZE
    const width = Math.min(MAX_RESIZE, Math.max(min, Math.round(current.startWidth + (event.clientX - current.startX) / current.scale)))
    const next = { ...current, width }
    dragRef.current = next
    setDrag(next)
  }

  const endResize = (event: ReactPointerEvent<HTMLSpanElement>, column: DataTableColumn<Row, Id>) => {
    const current = dragRef.current
    if (!current || current.id !== column.id) return
    event.preventDefault()
    // A plain click on the handle is not a resize: do not pin an auto-width column to a number.
    if (current.width !== current.startWidth) prefs.setWidth(column.id, current.width, containerWidth)
    dragRef.current = null
    setDrag(null)
    event.currentTarget.releasePointerCapture?.(event.pointerId)
  }

  const cancelResize = (event: ReactPointerEvent<HTMLSpanElement>) => {
    dragRef.current = null
    setDrag(null)
    event.currentTarget.releasePointerCapture?.(event.pointerId)
  }

  const resizeByKey = (event: ReactKeyboardEvent<HTMLSpanElement>, column: DataTableColumn<Row, Id>) => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
    event.preventDefault()
    const current = widthFor(column) ?? column.minWidth ?? MIN_RESIZE
    const step = event.shiftKey ? 32 : 8
    const next = current + (event.key === 'ArrowRight' ? step : -step)
    prefs.setWidth(column.id, Math.max(column.minWidth ?? MIN_RESIZE, next), containerWidth)
  }

  // Long press (touch, or mouse at phone width): after HOLD_MS without moving more than HOLD_SLOP, report the row, so the
  // page can enter select mode. The click that follows the release is swallowed.
  const hold = useRef<{ timer: number; x: number; y: number } | null>(null)
  const swallowClick = useRef(false)
  const cancelHold = () => {
    if (hold.current) window.clearTimeout(hold.current.timer)
    hold.current = null
  }
  const startHold = (event: ReactPointerEvent<HTMLTableRowElement>, id: string) => {
    if (!onRowLongPress) return
    // A press while a menu is open is the tap that closes it, not the start of a selection.
    if (document.querySelector('[role="menu"]')) return
    // Touch anywhere; a mouse only at phone width, so responsive-design modes that send mouse
    // events can try it, while a desktop drag never selects a row.
    if (event.pointerType !== 'touch' && !(event.button === 0 && window.matchMedia?.(RAIL_BAR_QUERY).matches)) return
    if ((event.target as Element).closest('td.act')) return
    cancelHold()
    hold.current = {
      x: event.clientX,
      y: event.clientY,
      timer: window.setTimeout(() => {
        hold.current = null
        swallowClick.current = true
        navigator.vibrate?.(10)
        onRowLongPress(id)
      }, HOLD_MS),
    }
  }
  const moveHold = (event: ReactPointerEvent<HTMLTableRowElement>) => {
    const h = hold.current
    if (h && Math.hypot(event.clientX - h.x, event.clientY - h.y) > HOLD_SLOP) cancelHold()
  }

  const interactive = onRowSelect !== undefined || onRowOpen !== undefined || onRowDoubleClick !== undefined
  const modifiers = (event: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => ({
    shift: event.shiftKey,
    meta: event.metaKey,
    ctrl: event.ctrlKey,
  })
  // Only when the columns outgrow the wrapper does a pinned column need its own edge: at rest it
  // must look like any other cell.
  const overflowing = containerWidth > 0 && tableWidth > containerWidth

  // The pinned column has no ground of its own, so nothing may show behind it: every other cell is
  // faded out over the last EDGE_FADE px before the pinned column and clipped away from its left
  // edge on. The scroll position decides this per cell, so it is applied here rather than in CSS.
  const clipBehindPinned = () => {
    const wrap = scroll.current
    if (!wrap) return
    const cells = Array.from(wrap.querySelectorAll<HTMLElement>('th:not(.pinned), td:not(.pinned)'))
    const pin = wrap.querySelector<HTMLElement>('td.pinned, th.pinned')
    // Only a table that is not cards scrolls sideways: a dt-flat one from the wide width, a plain one above the phone's.
    const tableFrom = wrap.querySelector('table.dt-flat') ? WIDE_TABLE : RAIL_QUERY
    const wide = typeof window.matchMedia === 'function' && window.matchMedia(tableFrom).matches
    const pinLeft = pin && wide && wrap.hasAttribute('data-overflow') ? pin.getBoundingClientRect().left : undefined
    // Read every box first, then write, so the pass is one layout.
    const boxes = cells.map((cell) => (pinLeft === undefined ? null : cell.getBoundingClientRect()))
    cells.forEach((cell, index) => {
      const box = boxes[index]
      const fadeStart = pinLeft === undefined ? 0 : pinLeft - EDGE_FADE
      let mask = ''
      if (box && box.width > 0 && box.right > fadeStart) {
        const from = Math.max(0, fadeStart - box.left)
        const to = Math.max(from, pinLeft! - box.left)
        mask = `linear-gradient(to right, #000 ${from}px, transparent ${to}px)`
      }
      if (cell.style.maskImage !== mask) {
        cell.style.maskImage = mask
        cell.style.webkitMaskImage = mask
      }
    })
  }
  useLayoutEffect(clipBehindPinned)
  const cellClasses = (column: DataTableColumn<Row, Id>, extra?: string) =>
    [extra, column.numeric ? 'n' : '', column.pinned ? 'pinned' : ''].filter(Boolean).join(' ') || undefined

  return (
    <>
    <div
      className="dt-scroll"
      ref={scroll}
      data-overflow={overflowing ? '' : undefined}
      onScroll={clipBehindPinned}
    >
      <table
        className={compact ? 'dt dt-phone' : className ? `dt ${className}` : 'dt'}
        aria-label={label}
        data-turn={turn.way}
        style={{ width: `${tableWidth}px` }}
      >
        <colgroup>
          {visible.map((column) => {
            const width = widthFor(column)
            return (
              <col
                key={column.id}
                className={`col-${column.id}`}
                style={width === undefined ? undefined : { width: `${width}px` }}
              />
            )
          })}
        </colgroup>
        <thead>
          <tr>
            {visible.map((column) => {
              const active = effectiveSort?.id === column.id
              return (
                <th
                  key={column.id}
                  className={cellClasses(column)}
                  data-pinned={column.pinned}
                  aria-label={column.header}
                  aria-sort={column.sortValue ? (active ? (sortDir === 'asc' ? 'ascending' : 'descending') : 'none') : undefined}
                >
                  {column.sortValue ? (
                    <button type="button" className="sort" title={column.headerTitle} onClick={() => toggleSort(column.id)}>
                      {column.headerHidden ? <span className="sr">{column.header}</span> : column.header}
                      {active && (controlledSort ? true : chosenSort === column.id) && (
                        <span className="arrow" aria-hidden="true">{sortDir === 'asc' ? '↑' : '↓'}</span>
                      )}
                    </button>
                  ) : (
                    <span className={column.headerHidden ? 'sr' : undefined} title={column.headerTitle}>
                      {column.header}
                    </span>
                  )}
                  {column.resizable !== false && (
                    <span
                      className="resize"
                      data-press="none"
                      data-active={drag?.id === column.id || undefined}
                      role="separator"
                      aria-orientation="vertical"
                      aria-label={`Resize ${column.header} column`}
                      aria-valuemin={column.minWidth ?? MIN_RESIZE}
                      aria-valuemax={MAX_RESIZE}
                      aria-valuenow={widthFor(column)}
                      tabIndex={0}
                      onPointerDown={(event) => startResize(event, column)}
                      onPointerMove={(event) => moveResize(event, column)}
                      onPointerUp={(event) => endResize(event, column)}
                      onPointerCancel={cancelResize}
                      onDoubleClick={(event) => {
                        event.preventDefault()
                        prefs.resetWidth(column.id)
                      }}
                      onKeyDown={(event) => resizeByKey(event, column)}
                    />
                  )}
                </th>
              )
            })}
          </tr>
        </thead>
        {/* A new key for each turn starts the slide again. Its end takes the mark (and the paint containment) away. */}
        <tbody key={turn.count} onAnimationEnd={(event) => { if (event.target === event.currentTarget) setTurn((now) => ({ ...now, way: undefined })) }}>
          {loading &&
            Array.from({ length: loadingRows }, (_, index) => (
              <tr key={`skeleton-${index}`}>
                <td colSpan={Math.max(1, visible.length)}>
                  <SkeletonBar width="60%" />
                </td>
              </tr>
            ))}
          {shownRows.map((row) => {
            const id = rowKey(row)
            const isSelected = selectedIds?.has(id) ?? false
            const expanded = !!renderDetail && (expandedIds?.has(id) ?? false)
            return (
              <Fragment key={id}>
              <tr
                data-row={id}
                aria-expanded={renderDetail ? expanded : undefined}
                className={rowClassName?.(row)}
                data-selected={isSelected ? '' : undefined}
                data-interactive={interactive ? '' : undefined}
                data-press={interactive ? '' : undefined}
                tabIndex={interactive ? 0 : undefined}
                onPointerDown={(event) => startHold(event, id)}
                onPointerMove={moveHold}
                onPointerUp={cancelHold}
                onPointerCancel={cancelHold}
                onContextMenu={onRowLongPress ? (event) => { if (hold.current || swallowClick.current) event.preventDefault() } : undefined}
                onClickCapture={(event) => {
                  if (!swallowClick.current) return
                  swallowClick.current = false
                  event.stopPropagation()
                  event.preventDefault()
                }}
                onClick={(event) => {
                  // The first click of a double-click toggles; the second must not undo it.
                  if (event.detail > 1) return
                  if ((event.target as Element).closest('td.act')) return
                  // Outside select mode a click opens the row, at any width. Shift, meta and ctrl
                  // do the same: a selection never starts while the mode is off.
                  if (plainClickOpens && !selecting) {
                    onRowOpen?.(id)
                    return
                  }
                  onRowSelect?.(id, modifiers(event))
                }}
                onDoubleClick={(event) => {
                  if ((event.target as Element).closest('td.act')) return
                  // On a phone, two quick taps in select mode are two toggles, not an edit.
                  if (plainClickOpens && selecting && window.matchMedia?.(RAIL_BAR_QUERY).matches) return
                  onRowDoubleClick?.(id)
                }}
                onKeyDown={(event) => {
                  if (event.target !== event.currentTarget) return
                  if (event.key === 'Enter' && onRowOpen) {
                    event.preventDefault()
                    onRowOpen(id)
                  } else if (event.key === ' ' && onRowSelect && (!plainClickOpens || selecting)) {
                    event.preventDefault()
                    onRowSelect(id, modifiers(event))
                  }
                }}
              >
                {visible.map((column, index) => (
                  <td
                    key={column.id}
                    className={cellClasses(column, column.cellClassName)}
                    data-pinned={column.pinned}
                    data-label={column.label === false ? undefined : column.label ?? column.header}
                    title={column.cellTitle?.(row)}
                  >
                    {/* A native table has no selection state on its rows, and role="grid" would
                        promise arrow-key navigation this table does not have. A row that is
                        selected says so in its first cell instead. */}
                    {index === 0 && isSelected && <span className="sr">Selected</span>}
                    {column.render(row)}
                  </td>
                ))}
              </tr>
              {expanded && (
                <tr className="dt-detail" data-detail-for={id}>
                  <td colSpan={Math.max(1, visible.length)}>{renderDetail(row)}</td>
                </tr>
              )}
              </Fragment>
            )
          })}
        </tbody>
      </table>
    </div>
    {!pageSize && ordered.length > room && (
      <button type="button" className="btn dt-more" onClick={() => setUnfolded((n) => n + 1)}>
        <span>Show More</span><span className="dt-more-left">{ordered.length - room} more</span>
      </button>
    )}
    {(pageSize || pagerExtra) && (
      <div className="pager-row">
        {pageSize && (
          <Pagination
            label={`${label} pages`}
            page={current + 1}
            pages={pages}
            onPage={(next) => setPage(next - 1)}
          />
        )}
        {pagerExtra}
      </div>
    )}
    </>
  )
}
