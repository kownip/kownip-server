import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { LogsIcon } from '../icons'
import { SettingsArea, SettingsSection } from './Settings'
import { SettingsTabs, type SettingsTabItem } from './SettingsTabs'

const TWO: SettingsTabItem[] = [
  { id: 'layout', label: 'Layout', sub: [{ id: 'layout-home', label: 'Home' }, { id: 'layout-title', label: 'Title' }] },
  { id: 'theme', label: 'Theme' },
  { id: 'motion', label: 'Motion', sub: [{ id: 'motion-pages', label: 'Pages' }, { id: 'motion-player', label: 'Player' }] },
]
const ONE: SettingsTabItem[] = [{ id: 'log', label: 'Log' }, { id: 'files', label: 'Files' }]

/** A screen as wide as a phone (760px and below) or wider. */
const screenIs = (phone: boolean) =>
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: phone && query.includes('max-width: 760px'), addEventListener: vi.fn(), removeEventListener: vi.fn() })))

/** jsdom has no layout: every tab is drawn 100px wide, one after the other in its list, and every element is on screen. */
const offsetLeft = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetLeft')!
const offsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetWidth')!
beforeEach(() => {
  screenIs(false)
  const place = (el: HTMLElement) => (el.getAttribute('role') === 'tab' && el.parentElement ? Array.from(el.parentElement.querySelectorAll('[role="tab"]')).indexOf(el) : -1)
  Object.defineProperty(HTMLElement.prototype, 'offsetLeft', { configurable: true, get(this: HTMLElement) { return Math.max(place(this), 0) * 100 } })
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, get(this: HTMLElement) { return place(this) >= 0 ? 100 : 0 } })
  vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([new DOMRect(0, 0, 100, 40)] as unknown as DOMRectList)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  Object.defineProperty(HTMLElement.prototype, 'offsetLeft', offsetLeft)
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', offsetWidth)
})

const body = (panel: string) => <button type="button">Control in {panel}</button>

test('the arrows move the focus and do not choose; Enter (a click on the focused tab) chooses; the edges go on to the sub tabs and the side rail', () => {
  const onChange = vi.fn()
  render(
    <div className="app">
      <nav className="side-rail"><a href="#/preferences" data-to="/preferences" aria-current="page">Preferences</a></nav>
      <SettingsTabs label="Appearance areas" tabs={TWO} tab="motion" onChange={onChange}>{body}</SettingsTabs>
    </div>,
  )
  const layout = screen.getByRole('tab', { name: 'Layout' })
  layout.focus()
  fireEvent.keyDown(layout, { key: 'ArrowRight' })
  expect(screen.getByRole('tab', { name: 'Theme' })).toHaveFocus()
  fireEvent.keyDown(document.activeElement!, { key: 'End' })
  const motion = screen.getByRole('tab', { name: 'Motion' })
  expect(motion).toHaveFocus()
  fireEvent.keyDown(motion, { key: 'ArrowRight' })
  expect(screen.getByRole('tab', { name: 'Pages' })).toHaveFocus()
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft' })
  expect(motion).toHaveFocus()
  expect(onChange).not.toHaveBeenCalled()

  fireEvent.keyDown(motion, { key: 'Home' })
  expect(layout).toHaveFocus()
  fireEvent.keyDown(layout, { key: 'ArrowLeft' })
  expect(screen.getByRole('link', { name: 'Preferences' })).toHaveFocus()
  expect(onChange).not.toHaveBeenCalled()

  fireEvent.click(layout)
  expect(onChange).toHaveBeenCalledExactlyOnceWith('layout')
})

test('Arrow Down goes from a tab into the open tab panel', () => {
  render(<SettingsTabs label="Appearance areas" tabs={TWO} tab="layout" onChange={() => {}}>{body}</SettingsTabs>)
  const tab = screen.getByRole('tab', { name: 'Home' })
  tab.focus()
  fireEvent.keyDown(tab, { key: 'ArrowDown' })
  expect(screen.getByRole('button', { name: 'Control in layout-home' })).toHaveFocus()
})

test('dragging across the tabs previews what is under the pointer; letting go chooses it', () => {
  const onChange = vi.fn()
  const onPreview = vi.fn()
  const panels: string[] = []
  render(<SettingsTabs label="Appearance areas" tabs={TWO} tab="layout" onChange={onChange} onPreview={onPreview}>{(panel) => { panels.push(panel); return body(panel) }}</SettingsTabs>)
  const main = screen.getByRole('tablist', { name: 'Appearance areas' })
  act(() => {
    fireEvent.pointerDown(screen.getByRole('tab', { name: 'Layout' }), { pointerId: 1, pointerType: 'mouse', button: 0, clientX: 50 })
    // Past the slop, over the middle of the second tab (100 to 200).
    fireEvent.pointerMove(main, { pointerId: 1, pointerType: 'mouse', clientX: 150 })
  })
  expect(onPreview).toHaveBeenLastCalledWith('theme', undefined)
  expect(screen.getByRole('button', { name: 'Control in theme' })).toBeTruthy()
  expect(onChange).not.toHaveBeenCalled()
  act(() => { fireEvent.pointerUp(main, { pointerId: 1, pointerType: 'mouse' }) })
  expect(onPreview).toHaveBeenLastCalledWith(undefined, undefined)
  expect(onChange).toHaveBeenCalledExactlyOnceWith('theme')

  // The sub tabs preview too, inside their main tab's panel.
  onPreview.mockClear()
  const pages = screen.getByRole('tablist', { name: 'Layout pages' })
  act(() => {
    fireEvent.pointerDown(within(pages).getByRole('tab', { name: 'Home' }), { pointerId: 2, pointerType: 'mouse', button: 0, clientX: 50 })
    fireEvent.pointerMove(pages, { pointerId: 2, pointerType: 'mouse', clientX: 150 })
  })
  expect(onPreview).toHaveBeenLastCalledWith('layout', 'layout-title')
  expect(screen.getByRole('tabpanel')).toHaveAttribute('id', 'tabpanel-layout')
  expect(panels.at(-1)).toBe('layout-title')
  act(() => { fireEvent.pointerUp(pages, { pointerId: 2, pointerType: 'mouse' }) })
  expect(onChange).toHaveBeenLastCalledWith('layout', 'layout-title')
})

test('phone, two levels: the main tabs share the width and the open tab sub tabs are a row of chips under them', () => {
  screenIs(true)
  const onChange = vi.fn()
  // As the pages do: the body is a SettingsArea, the sub tab's panel inside its main tab's.
  const { container } = render(
    <SettingsTabs label="Appearance areas" tabs={TWO} tab="layout" sub="layout-title" onChange={onChange}>
      {(panel) => <SettingsArea area={panel} tab={panel}>{body}</SettingsArea>}
    </SettingsTabs>,
  )
  const bar = container.querySelector('.kow-set-tabbar')!
  expect(bar).toHaveAttribute('data-levels', '2')
  expect(bar).toHaveAttribute('data-phone')
  const main = screen.getByRole('tablist', { name: 'Appearance areas' })
  expect(main.closest('.kow-tabs')).toBeTruthy()
  expect(main).not.toHaveClass('kow-chips')
  expect(container.querySelector('.kow-set-tabstrip')).toBeNull()
  const chips = screen.getByRole('tablist', { name: 'Layout pages' })
  expect(chips).toHaveClass('kow-chips')
  expect(chips.closest('.kow-chips-bar')).toBeTruthy()
  expect(within(chips).getByRole('tab', { name: 'Title' })).toHaveAttribute('aria-selected', 'true')

  fireEvent.click(within(chips).getByRole('tab', { name: 'Home' }))
  expect(onChange).toHaveBeenLastCalledWith('layout', 'layout-home')

  // Each chosen tab controls a panel that is there, and no id is used twice.
  const controlled = screen.getAllByRole('tab', { selected: true }).map((tab) => tab.getAttribute('aria-controls'))
  expect(controlled).toEqual(['tabpanel-layout', 'tabpanel-layout-title'])
  for (const id of controlled) expect(document.getElementById(id!)).toHaveAttribute('role', 'tabpanel')
  const ids = Array.from(document.querySelectorAll('[id]'), (el) => el.id)
  expect(new Set(ids).size).toBe(ids.length)
})

test('wide, one level: plain tabs, and the page own button at the end of the bar', () => {
  const { container } = render(<SettingsTabs label="Log views" tabs={ONE} tab="files" onChange={() => {}} end={<button type="button">Reset all</button>} />)
  const list = screen.getByRole('tablist', { name: 'Log views' })
  expect(list).not.toHaveClass('kow-chips')
  expect(container.querySelector('.kow-set-tabstrip')).toBeNull()
  expect(screen.getByRole('tab', { name: 'Files' })).toHaveAttribute('aria-selected', 'true')
  expect(container.querySelector('.kow-set-tabbar-end')).toContainElement(screen.getByRole('button', { name: 'Reset all' }))
})

test('phone, one level: the tabs and the open body are one folder, with one shape for each tab; a wide screen keeps the strip', () => {
  screenIs(true)
  // The folder is measured as a block; jsdom gives it no size.
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, get: () => 362 })
  const onChange = vi.fn()
  const tabs = <SettingsTabs label="Log areas" tabs={ONE} tab="log" onChange={onChange}>{body}</SettingsTabs>
  const { container, unmount } = render(tabs)
  expect(container.querySelector('.kow-chips')).toBeNull()
  expect(container.querySelectorAll('.kow-folder-shape g')).toHaveLength(2)
  expect(container.querySelectorAll('.kow-folder-shape g[data-open]')).toHaveLength(1)
  expect(container.querySelector('.kow-folder-body')).toContainElement(screen.getByRole('button', { name: 'Control in log' }))

  const log = screen.getByRole('tab', { name: 'Log', selected: true })
  log.focus()
  fireEvent.keyDown(log, { key: 'ArrowRight' })
  const files = screen.getByRole('tab', { name: 'Files' })
  expect(files).toHaveFocus()
  expect(onChange).not.toHaveBeenCalled()
  fireEvent.click(files)
  expect(onChange).toHaveBeenCalledExactlyOnceWith('files')

  unmount()
  screenIs(false)
  const wide = render(tabs)
  expect(wide.container.querySelector('.kow-folder')).toBeNull()
})

test('phone, four tabs: icons in a folder when each tab has one, chips when not', () => {
  screenIs(true)
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, get: () => 358 })
  const four = ['Log', 'Files', 'Debug', 'Old'].map((label) => ({ id: label.toLowerCase(), label }))
  const { container, rerender } = render(<SettingsTabs label="Log areas" tabs={four} tab="log" onChange={() => {}}>{body}</SettingsTabs>)
  expect(container.querySelector('.kow-chips')).toBeTruthy()
  expect(container.querySelector('.kow-folder')).toBeNull()
  rerender(<SettingsTabs label="Log areas" tabs={four.map((t) => ({ ...t, icon: LogsIcon }))} tab="log" onChange={() => {}}>{body}</SettingsTabs>)
  expect(container.querySelector('.kow-chips')).toBeNull()
  expect(container.querySelectorAll('.kow-folder[data-icons] [role="tab"] svg')).toHaveLength(4)
  expect(screen.getByRole('tab', { name: 'Files' })).toBeInTheDocument()
})

test('phone: a section title that repeats a tab is for screen readers; another title shows', () => {
  screenIs(true)
  render(
    <SettingsTabs label="Log areas" tabs={ONE} tab="log" onChange={() => {}}>
      {() => <><SettingsSection title="Log" about="">a</SettingsSection><SettingsSection title="Server" about="">b</SettingsSection></>}
    </SettingsTabs>,
  )
  expect(screen.getByRole('heading', { name: 'Log' })).toHaveAttribute('data-in-tab')
  expect(screen.getByRole('heading', { name: 'Server' })).not.toHaveAttribute('data-in-tab')
})
