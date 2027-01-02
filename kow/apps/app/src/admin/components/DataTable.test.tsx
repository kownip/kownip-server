import type { ReactNode } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { DataTable, type DataTableColumn } from './DataTable'
import { localStorageTablePrefs, useTablePrefs } from './tablePrefs'

interface Row {
  id: string
  name: string
  score?: number
  note: string
}

const COLUMNS: DataTableColumn<Row>[] = [
  { id: 'name', header: 'Name', minWidth: 140, hideable: false, render: (row) => row.name, sortValue: (row) => row.name },
  { id: 'score', header: 'Score', numeric: true, defaultWidth: 100, minWidth: 60, render: (row) => row.score ?? '—', sortValue: (row) => row.score },
  { id: 'note', header: 'Note', defaultHidden: true, render: (row) => row.note },
  { id: 'act', header: 'Actions', defaultWidth: 44, hideable: false, headerHidden: true, label: false, resizable: false, cellClassName: 'act', pinned: 'right', render: () => <button type="button">Menu</button> },
]
const DEFAULTS = COLUMNS.filter((column) => column.defaultHidden).map((column) => column.id)
const ROWS: Row[] = [
  { id: 'a', name: 'Beta', score: 2, note: 'B' },
  { id: 'b', name: 'Alpha', score: undefined, note: 'A' },
  { id: 'c', name: 'Gamma', score: 1, note: 'C' },
]

const store = localStorageTablePrefs('test.table')

function Toy({
  selected,
  onSelect,
  onOpen,
  onDoubleClick,
  onOrderChange,
  initialSort = { id: 'score', dir: 'asc' },
  pageSize,
  pagerExtra,
}: {
  selected?: ReadonlySet<string>
  onSelect?: (id: string, modifiers: { shift: boolean; meta: boolean; ctrl: boolean }) => void
  onOpen?: (id: string) => void
  onDoubleClick?: (id: string) => void
  onOrderChange?: (ids: string[]) => void
  initialSort?: { id: 'name' | 'score'; dir: 'asc' | 'desc' }
  pageSize?: number
  pagerExtra?: ReactNode
}) {
  const prefs = useTablePrefs(store, DEFAULTS)
  return (
    <>
      <button type="button" onClick={() => prefs.toggle('score')}>Hide score</button>
      <button type="button" onClick={() => prefs.toggle('note')}>Show note</button>
      <DataTable
        label="Toy"
        rows={ROWS}
        columns={COLUMNS}
        rowKey={(row) => row.id}
        initialSort={initialSort}
        prefs={prefs}
        selectedIds={selected}
        onRowSelect={onSelect}
        onRowOpen={onOpen}
        onRowDoubleClick={onDoubleClick}
        onOrderChange={onOrderChange}
        pageSize={pageSize}
        pagerExtra={pagerExtra}
      />
    </>
  )
}

const table = () => screen.getByRole('table', { name: 'Toy' })
const names = () => within(table()).getAllByRole('row').slice(1).map((row) => within(row).getAllByRole('cell')[0]?.textContent)

beforeEach(() => {
  localStorage.clear()
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

/** jsdom has no layout, so the wrapper width the observer would report is supplied by hand. */
function container(width: number) {
  const callbacks: ResizeObserverCallback[] = []
  class FakeObserver {
    private callback: ResizeObserverCallback
    constructor(callback: ResizeObserverCallback) {
      this.callback = callback
      callbacks.push(callback)
    }
    observe() {
      this.report(width)
    }
    unobserve() {}
    disconnect() {}
    report(next: number) {
      this.callback(
        [{ contentRect: { width: next } } as ResizeObserverEntry],
        this as unknown as ResizeObserver,
      )
    }
  }
  vi.stubGlobal('ResizeObserver', FakeObserver)
  return {
    resize(next: number) {
      for (const callback of callbacks) {
        callback([{ contentRect: { width: next } } as ResizeObserverEntry], {} as ResizeObserver)
      }
    },
  }
}

const colWidth = (id: string) => (table().querySelector(`col.col-${id}`) as HTMLElement).style.width
const savedWidths = () => (JSON.parse(localStorage.getItem('test.table') ?? '{}') as { widths?: Record<string, number> }).widths

test('a hidden column leaves the header and every row, and the choice is remembered', () => {
  const { unmount } = render(<Toy />)
  expect(within(table()).queryByRole('columnheader', { name: 'Note' })).toBeNull()
  expect(table().querySelectorAll('td')).toHaveLength(ROWS.length * 3)

  fireEvent.click(screen.getByRole('button', { name: 'Hide score' }))
  expect(within(table()).queryByRole('columnheader', { name: 'Score' })).toBeNull()
  expect(table().querySelectorAll('col.col-score')).toHaveLength(0)
  expect(table().querySelectorAll('td')).toHaveLength(ROWS.length * 2)

  unmount()
  render(<Toy />)
  expect(within(table()).queryByRole('columnheader', { name: 'Score' })).toBeNull()

  fireEvent.click(screen.getByRole('button', { name: 'Show note' }))
  expect(within(table()).getByRole('columnheader', { name: 'Note' })).toBeInTheDocument()
})

test('dragging a handle resizes the column, persists on release, and double-click resets it', () => {
  render(<Toy />)
  const handle = screen.getByRole('separator', { name: 'Resize Score column' })
  const col = () => table().querySelector('col.col-score') as HTMLElement

  expect(col().style.width).toBe('100px')
  expect(handle).toHaveAttribute('aria-valuenow', '100')

  fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientX: 200 })
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 260 })
  expect(col().style.width).toBe('160px')
  expect(handle).toHaveAttribute('aria-valuenow', '160')

  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 260 })
  const saved = JSON.parse(localStorage.getItem('test.table') ?? '{}') as { widths?: Record<string, number> }
  expect(saved.widths?.score).toBe(160)

  fireEvent.doubleClick(handle)
  expect(col().style.width).toBe('100px')
  const reset = JSON.parse(localStorage.getItem('test.table') ?? '{}') as { widths?: Record<string, number> }
  expect(reset.widths?.score).toBeUndefined()
})

test('keyboard arrows resize and persist the chosen width', () => {
  container(640)
  render(<Toy />)
  const handle = screen.getByRole('separator', { name: 'Resize Score column' })

  fireEvent.keyDown(handle, { key: 'ArrowRight' })
  expect(colWidth('score')).toBe('108px')
  expect(savedWidths()?.score).toBe(108)

  fireEvent.keyDown(handle, { key: 'ArrowLeft', shiftKey: true })
  expect(colWidth('score')).toBe('76px')
  expect(savedWidths()?.score).toBe(76)
})

test('the remainder follows the wrapper when it resizes', () => {
  const wrapper = container(640)
  render(<Toy />)
  expect(colWidth('name')).toBe('496px')

  act(() => wrapper.resize(800))
  expect(colWidth('name')).toBe('656px')
  expect(table().style.width).toBe('800px')
})

test('widening a right-hand column moves the columns after it, and only its own width is saved', () => {
  container(640)
  render(<Toy />)
  const handle = screen.getByRole('separator', { name: 'Resize Score column' })
  const actionsWidth = colWidth('act')

  fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientX: 200 })
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 300 })
  expect(colWidth('score')).toBe('200px')
  expect(colWidth('name')).toBe('496px')
  expect(colWidth('act')).toBe(actionsWidth)
  expect(table().style.width).toBe('740px')
  expect(savedWidths()?.score).toBeUndefined() // the drag in progress is not persisted
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 300 })

  // Released: the main column gives the width back, so nothing is pushed out of sight.
  expect(savedWidths()).toEqual({ score: 200 })
  expect(colWidth('name')).toBe('396px')
  expect(table().style.width).toBe('640px')
})

test('a width of the main column that an older version saved by itself is not used', () => {
  // What a drag of another column on a large screen left behind: no room beside it.
  localStorage.setItem('test.table', JSON.stringify({ v: 1, hidden: ['note'], widths: { name: 1250, score: 200 } }))
  container(640)
  render(<Toy />)
  expect(colWidth('name')).toBe('396px')
  expect(colWidth('score')).toBe('200px')
  expect(table().style.width).toBe('640px')
})

test('a width of the main column made on a large screen gives up the room a smaller one does not have', () => {
  const wrapper = container(2000)
  render(<Toy />)
  const handle = screen.getByRole('separator', { name: 'Resize Name column' })
  fireEvent.keyDown(handle, { key: 'ArrowLeft' })
  expect(colWidth('name')).toBe('1848px')
  act(() => wrapper.resize(900))
  expect(colWidth('name')).toBe('748px')
  expect(Number.parseInt(table().style.width, 10)).toBeLessThanOrEqual(900)
})

test('stored preferences cannot hide a required column', () => {
  localStorage.setItem('test.table', JSON.stringify({ v: 1, hidden: ['name', 'act'], widths: {} }))
  render(<Toy />)

  expect(within(table()).getByRole('columnheader', { name: 'Name' })).toBeInTheDocument()
  expect(within(table()).getByRole('columnheader', { name: 'Actions' })).toBeInTheDocument()
  expect(within(table()).getByText('Beta')).toBeInTheDocument()
})

test('rows report selection and open only when the row itself is the target', () => {
  const select = vi.fn()
  const open = vi.fn()
  const double = vi.fn()
  render(<Toy selected={new Set(['a'])} onSelect={select} onOpen={open} onDoubleClick={double} />)

  const beta = within(table()).getByText('Beta').closest('tr')!
  expect(beta).toHaveAttribute('data-selected')
  expect(beta).toHaveAttribute('tabindex', '0')

  fireEvent.click(within(beta).getAllByRole('cell')[0]!)
  expect(select).toHaveBeenLastCalledWith('a', { shift: false, meta: false, ctrl: false })

  fireEvent.keyDown(beta, { key: ' ' })
  expect(select).toHaveBeenLastCalledWith('a', { shift: false, meta: false, ctrl: false })
  fireEvent.keyDown(beta, { key: 'Enter' })
  expect(open).toHaveBeenCalledWith('a')
  fireEvent.doubleClick(beta)
  expect(double).toHaveBeenCalledWith('a')

  select.mockClear()
  fireEvent.click(within(beta).getByRole('button', { name: 'Menu' }))
  expect(select).not.toHaveBeenCalled()
})

test('reports the visible row order after sorting', () => {
  const orders: string[][] = []
  render(<Toy onOrderChange={(ids) => orders.push(ids)} />)
  expect(orders.at(-1)).toEqual(['c', 'a', 'b'])

  fireEvent.click(within(table()).getByRole('columnheader', { name: 'Name' }).querySelector('button')!)
  expect(orders.at(-1)).toEqual(['b', 'a', 'c'])
})

test('a page size sorts first and pages after, with a pager below', () => {
  render(<Toy pageSize={2} initialSort={{ id: 'name', dir: 'asc' }} />)
  expect(names()).toEqual(['Alpha', 'Beta'])
  expect(screen.getByText('Page 1 of 2')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  expect(names()).toEqual(['Gamma'])
  expect(screen.getByText('Page 2 of 2')).toBeInTheDocument()
  // A new sort starts again at the first page, and the sort spans every page.
  fireEvent.click(within(within(table()).getByRole('columnheader', { name: 'Name' })).getByRole('button', { name: 'Name' }))
  expect(names()).toEqual(['Gamma', 'Beta'])
  expect(screen.getByText('Page 1 of 2')).toBeInTheDocument()
})

const FIT_COLUMNS: DataTableColumn<Row>[] = [
  { id: 'name', header: 'Name', minWidth: 140, hideable: false, render: (row) => row.name },
  { id: 'wide', header: 'Wide', defaultWidth: 200, minWidth: 100, render: (row) => row.note },
  { id: 'narrow', header: 'Narrow', defaultWidth: 150, minWidth: 100, render: (row) => row.score ?? '—' },
  { id: 'act', header: 'Actions', defaultWidth: 44, hideable: false, headerHidden: true, resizable: false, pinned: 'right', render: () => null },
]

function FitToy({ fit = true }: { fit?: boolean }) {
  const prefs = useTablePrefs(store, [])
  return <DataTable label="Toy" rows={ROWS} columns={FIT_COLUMNS} rowKey={(row) => row.id} prefs={prefs} fit={fit} />
}

const widthsOf = (...ids: string[]) => ids.map(colWidth)
const overflowing = () => table().closest('.dt-scroll')!.hasAttribute('data-overflow')

test('fit: the sized columns give up width in proportion to what they have over their minimum', () => {
  // At their defaults the columns need 140 + 200 + 150 + 44 = 534 px. Wide has 100 px over its minimum, Narrow 50.
  const wrapper = container(474)
  render(<FitToy />)
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['140px', '160px', '130px', '44px'])
  expect(table().style.width).toBe('474px')
  expect(overflowing()).toBe(false)

  // The pixel the rounding leaves goes to the first column: 134 px from 150 of slack is 89.3 and 44.7.
  act(() => wrapper.resize(400))
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['140px', '110px', '106px', '44px'])
  expect(table().style.width).toBe('400px')

  // Room for everything: the auto column takes the rest, as without fit.
  act(() => wrapper.resize(800))
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['406px', '200px', '150px', '44px'])
})

test('fit: below every minimum the table scrolls, and the pinned column keeps its width', () => {
  container(300)
  render(<FitToy />)
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['140px', '100px', '100px', '44px'])
  expect(table().style.width).toBe('384px')
  expect(overflowing()).toBe(true)
})

test('default widths shrink without fit too, and a column someone made wider keeps its width and the table scrolls', () => {
  container(474)
  render(<FitToy fit={false} />)
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['140px', '160px', '130px', '44px'])
  expect(overflowing()).toBe(false)
  cleanup()
  localStorage.setItem('test.table', JSON.stringify({ v: 1, hidden: [], widths: { wide: 300 }, rooms: { wide: 474 } }))
  render(<FitToy fit={false} />)
  expect(widthsOf('name', 'wide', 'narrow', 'act')).toEqual(['140px', '300px', '100px', '44px'])
  expect(overflowing()).toBe(true)
})

test('fit: a stored width shrinks like a default one and stays stored', () => {
  localStorage.setItem('test.table', JSON.stringify({ v: 1, hidden: [], widths: { wide: 300 } }))
  container(474)
  render(<FitToy />)
  // 160 px too wide; Wide has 200 px over its minimum and Narrow 50, so they give 128 and 32.
  expect(widthsOf('name', 'wide', 'narrow')).toEqual(['140px', '172px', '118px'])
  expect(savedWidths()?.wide).toBe(300)
})

test('fit: during a drag the other columns keep the width they had on screen', () => {
  container(474)
  render(<FitToy />)
  const handle = screen.getByRole('separator', { name: 'Resize Wide column' })
  fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientX: 200 })
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 220 })
  expect(colWidth('narrow')).toBe('130px')
  expect(colWidth('name')).toBe('140px')
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 220 })
  // Released: only the dragged column is stored, and the fit runs again from the stored widths.
  expect(savedWidths()?.narrow).toBeUndefined()
  expect(table().style.width).toBe('474px')
})

/** jsdom has no AnimationEvent, so React listens for the prefixed name there. */
const slideEnds = (el: Element) => fireEvent(el, new Event('webkitAnimationEnd', { bubbles: true }))

test('the page number is a button: it takes a number and opens that page, the last one when the number is too high', () => {
  render(<Toy pageSize={1} initialSort={{ id: 'name', dir: 'asc' }} />)
  const type = (value: string, key = 'Enter') => {
    fireEvent.click(screen.getByRole('button', { name: /^Page \d of 3$/ }))
    const field = screen.getByRole('spinbutton', { name: 'Page, 1 to 3' })
    fireEvent.change(field, { target: { value } })
    fireEvent.keyDown(field, { key })
  }
  type('2')
  // The keyboard goes on from the number.
  expect(screen.getByRole('button', { name: 'Page 2 of 3' })).toHaveFocus()
  expect(screen.getByText('Beta')).toBeInTheDocument()
  type('99')
  expect(screen.getByText('Gamma')).toBeInTheDocument()
  type('1', 'Escape')
  expect(screen.getByRole('button', { name: 'Page 3 of 3' })).toBeInTheDocument()
  type('')
  expect(screen.getByRole('button', { name: 'Page 3 of 3' })).toBeInTheDocument()
})

test('turning the page slides the new rows in from its side, and the mark goes when the slide ends', () => {
  render(<Toy pageSize={2} initialSort={{ id: 'name', dir: 'asc' }} />)
  const table = screen.getByRole('table')
  const body = () => table.querySelector('tbody')!
  expect(table).not.toHaveAttribute('data-turn')
  const first = body()
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  expect(table).toHaveAttribute('data-turn', 'forward')
  // A new body starts the animation again, also when the button is pressed before the last slide ended.
  expect(body()).not.toBe(first)
  // An animation inside a row is not the end of the slide.
  slideEnds(body().querySelector('tr')!)
  expect(table).toHaveAttribute('data-turn', 'forward')
  const second = body()
  slideEnds(second)
  expect(table).not.toHaveAttribute('data-turn')
  expect(body()).toBe(second)
  fireEvent.click(screen.getByRole('button', { name: /Previous/ }))
  expect(table).toHaveAttribute('data-turn', 'backward')
})

test('firstRows: the first rows, then Show More with how many are left; what is under the table stays there', () => {
  const rows = Array.from({ length: 23 }, (_, i) => ({ id: `r${i}`, name: `Row ${i}`, note: '' }))
  const Long = () => <><DataTable label="Rows" rows={rows} columns={COLUMNS} rowKey={(row) => row.id} prefs={useTablePrefs(store, DEFAULTS)} firstRows={10} /><button type="button">Settings</button></>
  render(<Long />)
  const count = () => screen.getAllByRole('row').length - 1
  expect(count()).toBe(10)
  fireEvent.click(screen.getByRole('button', { name: /Show More.*13/ }))
  expect(count()).toBe(20)
  fireEvent.click(screen.getByRole('button', { name: /Show More.*3/ }))
  expect(count()).toBe(23)
  expect(screen.queryByRole('button', { name: /Show More/ })).toBeNull()
  expect(screen.getByRole('button', { name: 'Settings' })).toBeInTheDocument()
})
