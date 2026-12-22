import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { BarList, CHART_COLOR, ColumnChart, Heatmap, LineChart, Meter, type ChartSeries } from './index'
import { CHAR_W, MARK, byteTicks, niceTicks, tickCount } from './chartScale'

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals() })

const two: ChartSeries[] = [{ id: 'm', name: 'Movies', color: '1' }, { id: 'e', name: 'Episodes', color: '2' }]
const columns = [
  { key: 'a', label: 'Dec 1', long: 'Mon, Dec 1', values: [2, 3] },
  { key: 'b', label: 'Dec 2', long: 'Tue, Dec 2', values: [1, 0], extra: [{ name: 'Size', value: '1 GB' }] },
]
const live = (plot: HTMLElement) => plot.querySelector('[aria-live]')

test('a column chart is a named figure with a keyboard-readable plot, a legend and a table', () => {
  render(<ColumnChart label="Plays per day" category="Day" series={two} columns={columns} format={String} empty="Nothing." />)
  const figure = screen.getByRole('figure', { name: 'Plays per day' })
  // the drawing itself is hidden: the plot, the legend and the table carry the numbers
  expect(figure.querySelector('svg')).toHaveAttribute('aria-hidden', 'true')
  expect(within(within(figure).getByRole('list', { name: 'Legend' })).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['Movies', 'Episodes'])

  const plot = within(figure).getByRole('group', { name: 'Plays per day. The arrow keys read each day.' })
  expect(plot).toHaveAttribute('tabindex', '0')
  fireEvent.keyDown(plot, { key: 'ArrowRight' })
  expect(live(plot)).toHaveTextContent('Mon, Dec 1: Movies 2, Episodes 3, Total 5')
  fireEvent.keyDown(plot, { key: 'ArrowRight' })
  expect(live(plot)).toHaveTextContent('Tue, Dec 2: Movies 1, Episodes 0, Total 1, Size 1 GB')
  fireEvent.keyDown(plot, { key: 'Home' })
  expect(live(plot)).toHaveTextContent('Mon, Dec 1')
  fireEvent.keyDown(plot, { key: 'Escape' })
  expect(live(plot)).toHaveTextContent('')

  const table = within(figure).getByRole('table', { name: 'Plays per day' })
  expect(within(table).getAllByRole('columnheader').map((th) => th.textContent)).toEqual(['Day', 'Movies', 'Episodes', 'Total', 'Size'])
  expect(within(table).getByRole('rowheader', { name: 'Tue, Dec 2' })).toBeInTheDocument()
})

test('a pointer over a column shows its tooltip, hidden from screen readers, which read the live line instead', () => {
  render(<ColumnChart label="Plays per day" category="Day" series={two} columns={columns} format={String} empty="Nothing." />)
  const plot = screen.getByRole('group', { name: /Plays per day/ })
  // jsdom lays nothing out: the plot is 640 wide from x 0, so x 600 is over the second column
  fireEvent.pointerMove(plot, { clientX: 600, clientY: 50 })
  const tip = plot.querySelector('.chart-tip')
  expect(tip).toHaveAttribute('aria-hidden', 'true')
  expect(tip).toHaveTextContent('Tue, Dec 2')
  expect(live(plot)).toHaveTextContent('')
  fireEvent.pointerLeave(plot)
  expect(plot.querySelector('.chart-tip')).toBeNull()
})

test('one series has no legend, and a chart with nothing in it says so instead of drawing', () => {
  const one: ChartSeries[] = [{ id: 'p', name: 'People', color: 'accent' }]
  render(<LineChart label="People per day" category="Day" series={one} points={[{ key: 'a', label: 'Dec 1', long: 'Mon, Dec 1', values: [3] }, { key: 'b', label: 'Dec 2', long: 'Tue, Dec 2', values: [5] }]} format={String} empty="Nobody." />)
  const figure = screen.getByRole('figure', { name: 'People per day' })
  expect(within(figure).queryByRole('list', { name: 'Legend' })).toBeNull()
  const plot = within(figure).getByRole('group', { name: /People per day/ })
  fireEvent.keyDown(plot, { key: 'End' })
  expect(live(plot)).toHaveTextContent('Tue, Dec 2: People 5')
  cleanup()

  render(<ColumnChart label="Plays per day" category="Day" series={two} columns={columns.map((c) => ({ ...c, values: [0, 0] }))} format={String} empty="Nobody played anything." />)
  const empty = screen.getByRole('figure', { name: 'Plays per day' })
  expect(empty).toHaveTextContent('Nobody played anything.')
  expect(empty.querySelector('svg')).toBeNull()
  expect(within(empty).queryByRole('table')).toBeNull()
})

test('a heatmap reads cell by cell, the up and down arrows moving a row, and has a table of every cell', () => {
  const values = [1, 0, 0, 4]
  render(
    <Heatmap label="Plays by hour" rows={['Mon', 'Tue']} columns={['00', '01']} marks={[0]} values={values}
      cellName={(r, c) => `${['Monday', 'Tuesday'][r]} ${c}:00`} format={String} valueName="Plays" empty="None." />,
  )
  const figure = screen.getByRole('figure', { name: 'Plays by hour' })
  const plot = within(figure).getByRole('group', { name: 'Plays by hour. The arrow keys read each hour.' })
  fireEvent.keyDown(plot, { key: 'ArrowRight' })
  expect(live(plot)).toHaveTextContent('Monday 0:00: Plays 1')
  fireEvent.keyDown(plot, { key: 'ArrowDown' })
  expect(live(plot)).toHaveTextContent('Tuesday 0:00: Plays 0')
  fireEvent.keyDown(plot, { key: 'End' })
  expect(live(plot)).toHaveTextContent('Tuesday 1:00: Plays 4')
  // the brightest step is the largest value; an empty cell has none
  const cells = plot.querySelectorAll('.chart-heat-grid .chart-heat-cell')
  expect([...cells].map((c) => c.getAttribute('data-level'))).toEqual(['2', '0', '0', '5'])
  const table = within(figure).getByRole('table', { name: 'Plays by hour' })
  expect(within(table).getAllByRole('row')).toHaveLength(3)
})

test('a bar list is a named list whose figures are text and whose bars are decoration', () => {
  render(<BarList label="Movies by plays" ordered items={[{ key: 'a', name: 'Heat', value: 6, display: '6 plays', detail: '2 h' }, { key: 'b', name: 'Ran', value: 3, display: '3 plays' }]} empty="None." />)
  const list = screen.getByRole('list', { name: 'Movies by plays' })
  expect(list.tagName).toBe('OL')
  const items = within(list).getAllByRole('listitem')
  expect(items[0]).toHaveTextContent('Heat6 plays2 h')
  expect(items[0]!.querySelector('.chart-bar-track')).toHaveAttribute('aria-hidden', 'true')
  expect(items[1]!.querySelector<HTMLElement>('.chart-bar-fill')!.style.inlineSize).toBe('50%')
  cleanup()
  render(<BarList label="Movies by plays" items={[]} empty="Nobody played a movie." />)
  expect(screen.getByText('Nobody played a movie.')).toBeInTheDocument()
  expect(screen.queryByRole('list')).toBeNull()
})

test('axis ticks are round numbers that reach the largest value', () => {
  expect(niceTicks(0)).toEqual([0, 1])
  expect(niceTicks(7)).toEqual([0, 2, 4, 6, 8])
  expect(niceTicks(95)).toEqual([0, 50, 100])
  expect(niceTicks(1234)).toEqual([0, 500, 1000, 1500])
})

test('failed work is a mark over its column, a line of the tooltip and the table, and no part of the total', () => {
  const withFailures = columns.map((c, i) => ({ ...c, failed: i === 1 ? 2 : undefined }))
  render(<ColumnChart label="Tasks per hour" category="Hour" series={two} columns={withFailures} format={String} empty="None." />)
  const figure = screen.getByRole('figure', { name: 'Tasks per hour' })
  expect(figure.querySelectorAll('.chart-failed')).toHaveLength(1)
  expect(within(within(figure).getByRole('list', { name: 'Legend' })).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['Movies', 'Episodes', 'Failed'])
  const plot = within(figure).getByRole('group', { name: /Tasks per hour/ })
  fireEvent.keyDown(plot, { key: 'End' })
  expect(live(plot)).toHaveTextContent('Tue, Dec 2: Movies 1, Episodes 0, Total 1, Failed 2, Size 1 GB')
  expect(within(within(figure).getByRole('table')).getAllByRole('columnheader').map((th) => th.textContent)).toEqual(['Hour', 'Movies', 'Episodes', 'Total', 'Failed', 'Size'])
  cleanup()
  // an hour in which everything failed is not an empty chart
  render(<ColumnChart label="Tasks per hour" category="Hour" series={two} columns={[{ key: 'a', label: '01', long: '01:00', values: [0, 0], failed: 1 }]} format={String} empty="None." />)
  expect(screen.queryByText('None.')).toBeNull()
})

test('a compact chart keeps its legend and its table for screen readers, with nothing to unfold', () => {
  render(<ColumnChart compact label="Plays per day" category="Day" series={two} columns={columns} format={String} empty="Nothing." />)
  const figure = screen.getByRole('figure', { name: 'Plays per day' })
  expect(figure).toHaveAttribute('data-compact')
  expect(within(figure).queryByText('Show the numbers')).toBeNull()
  expect(within(figure).getByRole('list', { name: 'Legend' })).toHaveClass('chart-sr')
  expect(within(figure).getByRole('table', { name: 'Plays per day' }).parentElement).toHaveClass('chart-sr')
  cleanup()
  render(<BarList compact label="Titles" items={[{ key: 'a', name: 'Heat', detail: '2 h', value: 1, display: '1 play' }]} empty="None." />)
  expect(screen.getByRole('listitem')).toHaveTextContent('Heat1 play')
  expect(screen.queryByText('2 h')).toBeNull()
})

test('a meter says its value in words', () => {
  render(<Meter label="Tasks at once" value={3} max={4} text="3 of 4" />)
  const meter = screen.getByRole('meter', { name: 'Tasks at once' })
  expect(meter).toHaveAttribute('aria-valuenow', '3')
  expect(meter).toHaveAttribute('aria-valuetext', '3 of 4')
  expect(meter.querySelector<HTMLElement>('.chart-bar-fill')!.style.inlineSize).toBe('75%')
})

test('a small plot gets fewer axis labels', () => {
  expect(tickCount(200)).toBe(4)
  expect(tickCount(136)).toBe(3)
  expect(tickCount(96)).toBe(2)
})

test('a byte axis is round in powers of 1024', () => {
  const MB = 1024 ** 2
  expect(byteTicks(14.3 * MB, 3)).toEqual([0, 5 * MB, 10 * MB, 15 * MB])
})

test('columns with no room between them touch, and keep their gap when there is room', () => {
  const day = (n: number) => Array.from({ length: n }, (_, i) => ({ key: String(i), label: '', long: `Sample ${i}`, values: [1, 1] }))
  const drawn = (n: number) => {
    const { container, unmount } = render(<ColumnChart label="Streams" category="Time" series={two} columns={day(n)} format={String} empty="None." />)
    const [a, b] = [...container.querySelectorAll('.chart-cols rect')].map((r) => ({ x: Number(r.getAttribute('x')), w: Number(r.getAttribute('width')) }))
    const result = { dense: container.querySelector('.chart-cols')!.hasAttribute('data-dense'), space: b!.x - a!.x - a!.w }
    unmount()
    return result
  }
  expect(drawn(30).dense).toBe(false)
  expect(drawn(30).space).toBeGreaterThan(1)
  expect(drawn(288).dense).toBe(true)
  expect(drawn(288).space).toBeCloseTo(0)
})

const SHARED = join(dirname(fileURLToPath(import.meta.url)), '../../../../../../packages/shared/src')
const tokens = readFileSync(join(SHARED, 'tokens/kow.css'), 'utf8')
const token = (name: string) => new RegExp(`--${name}:\\s*([^;]+);`).exec(tokens)?.[1]

test('the sizes drawn in SVG are the sizes of the tokens', () => {
  expect(`${MARK.radius}px`).toBe(token('radius-mark'))
  expect(`${MARK.gap}px`).toBe(token('chart-gap'))
  expect(`${MARK.line}px`).toBe(token('chart-line-w'))
})

test('every colour a chart can take has a token and a rule, and one split never uses a colour twice', () => {
  const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Charts.css'), 'utf8')
  for (const color of Object.values(CHART_COLOR)) expect(css).toContain(`[data-c='${color}']`)
  for (const n of [1, 2, 3, 4, 5, 6]) {
    expect(token(`chart-${n}`)).toMatch(/^#[0-9a-f]{6}$/)
    expect(css).toContain(`[data-c='${n}'] { --c: var(--chart-${n}); }`)
  }
  const { direct, directStream, transcode, movies, shows } = CHART_COLOR
  expect(new Set([direct, directStream, transcode]).size).toBe(3)
  expect(new Set([movies, shows]).size).toBe(2)
})

test.each(['line', 'column'] as const)('a %s chart is drawn at the size of its plot, however often the plot comes and goes', (kind) => {
  // jsdom has no layout: the plot gets its size from here, and the observer reports when the test says so.
  let width = 345
  const observed = new Map<Element, () => void>()
  vi.stubGlobal('ResizeObserver', class {
    private mine: Element[] = []
    private report: () => void
    constructor(report: () => void) { this.report = report }
    observe(el: Element) { this.mine.push(el); observed.set(el, this.report) }
    disconnect() { this.mine.forEach((el) => observed.delete(el)) }
  })
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => width)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(120)
  const chart = (value: number) => {
    const shared = { label: 'Egress', category: 'Time', series: [two[0]!], format: String, empty: 'Nothing.' }
    return kind === 'line'
      ? <LineChart {...shared} points={[{ key: 'a', label: 'a', long: 'a', values: [value] }]} />
      : <ColumnChart {...shared} columns={[{ key: 'a', label: 'a', long: 'a', values: [value] }]} />
  }
  const drawn = () => screen.getByRole('group', { name: /^Egress/ }).querySelector('svg')!.getAttribute('width')

  const view = render(chart(0))
  view.rerender(chart(1))
  expect(drawn()).toBe('345')

  view.rerender(chart(0))
  expect(observed.size).toBe(0)
  width = 500
  view.rerender(chart(1))
  expect(drawn()).toBe('500')

  width = 280
  act(() => observed.get(screen.getByRole('group', { name: /^Egress/ }))!())
  expect(drawn()).toBe('280')
})

test('the labels under a chart never touch, though the first and last are moved inside the drawing', () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(332)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(120)
  const points = Array.from({ length: 24 }, (_, i) => ({ key: String(i), label: '12:19 PM', long: String(i), values: [1] }))
  render(<LineChart compact label="Egress" category="Time" series={[two[0]!]} points={points} format={String} empty="Nothing." />)
  const at = [...screen.getByRole('group', { name: /^Egress/ }).querySelectorAll('text[text-anchor="middle"]')].map((t) => Number(t.getAttribute('x')))
  expect(at.length).toBeGreaterThan(1)
  for (let i = 1; i < at.length; i++) expect(at[i]! - at[i - 1]!).toBeGreaterThanOrEqual('12:19 PM'.length * CHAR_W + MARK.labelGap)
})
