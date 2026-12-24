import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, readStored, writeStored } from '@kow/shared'
import { HOME_LAYOUT } from '../../storageKeys'
import { reportFailedSave, saveStarted } from '../follow/failedSaves'
import { LAYOUT } from '../plan'
import { TabSection } from '../PreferenceTabs'

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
let libraries: object[]
let failLibraries = false

beforeEach(() => {
  libraries = [{ id: 'l1', name: 'Films', kind: 'movies', counts: { movies: 3 } }, { id: 'l2', name: 'Shows', kind: 'shows', counts: { series: 0 } }]
  failLibraries = false
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const path = String(url)
    if (path.includes('/libraries')) return failLibraries ? json({}, 500) : json({ items: libraries })
    if (path.includes('/collections')) return json({ items: [{ id: 'c1', name: 'Heists', library_id: 'l1', item_count: 2 }] })
    if (path.includes('/rows/just_added')) return json({ items: [{ id: 't1', kind: 'movie', title: 'T', genres: [], playable: true }], has_more: false })
    if (path.endsWith('/auth/me')) return json({ id: 'u1', username: 'bo', is_admin: false })
    return json({ items: [], has_more: false })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals(); saveStarted('home'); localStorage.clear() })

function open(layout?: object) {
  if (layout) writeStored(HOME_LAYOUT, layout)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(<QueryClientProvider client={client}><AuthProvider><MemoryRouter><TabSection tab={LAYOUT[0]!} /></MemoryRouter></AuthProvider></QueryClientProvider>)
}
const setting = (id: string) => within(document.querySelector<HTMLElement>(`[data-setting="${id}"]`)!)
const list = () => screen.findByRole('list', { name: 'Order of the rows on Home' })
const names = async () => [...(await list()).querySelectorAll('.ro-name')].map((el) => el.textContent)
const button = (name: string) => screen.getByRole('button', { name })
const DEFAULT = ['Continue watching', 'Just added', 'Top rated', 'Heists', 'Films', 'Shows']

test('the two switches are on by default and save at once; what only planned rows had is gone', () => {
  open()
  const hero = screen.getByRole('switch', { name: 'Hero banner' })
  expect(hero).toBeChecked()
  fireEvent.click(hero)
  fireEvent.click(screen.getByRole('switch', { name: 'Continue watching' }))
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: false, continueWatching: false })
  expect(document.querySelector('[data-setting="scroll"], [data-setting="row-length"]')).toBeNull()
  for (const id of ['hero', 'row-continue', 'row-order']) expect(setting(id).queryByText('Coming soon')).toBeNull()
})

test('Custom lists every row that Home can show, by name; Default hides the list and keeps the order', async () => {
  open()
  expect(screen.queryByRole('list', { name: 'Order of the rows on Home' })).toBeNull()
  fireEvent.click(screen.getByRole('radio', { name: 'Custom' }))
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  fireEvent.click(button('Move Shows up'))
  expect(await names()).toEqual(['Continue watching', 'Just added', 'Top rated', 'Heists', 'Shows', 'Films'])
  fireEvent.click(screen.getByRole('radio', { name: 'Default' }))
  expect(screen.queryByRole('list', { name: 'Order of the rows on Home' })).toBeNull()
  fireEvent.click(screen.getByRole('radio', { name: 'Custom' }))
  expect((await names()).slice(-2)).toEqual(['Shows', 'Films'])
})

test('Continue watching is in the list only while it is on, and comes back to its place', async () => {
  open({ rowOrder: 'custom', customOrder: ['library:l1', 'row:continue', 'row:just_added', 'row:top_rated', 'collection:c1', 'library:l2'], continueWatching: false })
  await waitFor(async () => expect(await names()).toEqual(['Films', 'Just added', 'Top rated', 'Heists', 'Shows']))
  fireEvent.click(screen.getByRole('switch', { name: 'Continue watching' }))
  expect((await names()).slice(0, 3)).toEqual(['Films', 'Continue watching', 'Just added'])
})

test('the up and down keys move a row, the focus goes with it, and the place is announced', async () => {
  open({ rowOrder: 'custom' })
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const grip = button('Move Films')
  grip.focus()
  for (let i = 0; i < 9; i++) fireEvent.keyDown(grip, { key: 'ArrowUp' })
  expect((await names())[0]).toBe('Films')
  expect(button('Move Films')).toHaveFocus()
  await waitFor(() => expect(screen.getAllByRole('status').map((s) => s.textContent)).toContain('Films: place 1 of 6.'))
  fireEvent.keyDown(grip, { key: 'ArrowDown' })
  expect((await names()).slice(0, 2)).toEqual(['Continue watching', 'Films'])
  expect(readStored(HOME_LAYOUT)?.customOrder).toEqual(['row:continue', 'library:l1', 'row:just_added', 'row:top_rated', 'collection:c1', 'library:l2'])
})

test('a button at an end does nothing, keeps the focus and says that it is off', async () => {
  open({ rowOrder: 'custom' })
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const up = button('Move Just added up')
  up.focus()
  fireEvent.click(up)
  expect(button('Move Just added up')).toHaveFocus()
  expect(button('Move Just added up')).toHaveAttribute('aria-disabled', 'true')
  fireEvent.click(button('Move Just added up'))
  expect((await names()).slice(0, 2)).toEqual(['Just added', 'Continue watching'])
})

test('a run of clicks on one spot moves one row, also when another row comes under the pointer', async () => {
  open({ rowOrder: 'custom' })
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const spot = { clientX: 600, clientY: 300 }
  fireEvent.click(button('Move Films up'), { detail: 1, ...spot })
  // Heists is under the pointer now, and then no button at all.
  fireEvent.click(button('Move Heists up'), { detail: 2, ...spot })
  fireEvent.click(await list(), { detail: 3, ...spot })
  expect(await names()).toEqual(['Continue watching', 'Films', 'Just added', 'Top rated', 'Heists', 'Shows'])
  // A click somewhere else is about the row that is there.
  fireEvent.click(button('Move Shows up'), { detail: 1, clientX: 600, clientY: 380 })
  expect((await names()).slice(-2)).toEqual(['Shows', 'Heists'])
})

test('a drag by the handle drops the row where the pointer is; Escape puts it back', async () => {
  open({ rowOrder: 'custom' })
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const ol = await list()
  // jsdom has no layout: rows of 50px with 10px between them.
  const rows = () => [...ol.children] as HTMLElement[]
  ol.getBoundingClientRect = () => ({ top: 0, bottom: 350 }) as DOMRect
  for (const el of rows()) {
    Object.defineProperty(el, 'offsetHeight', { get: () => 50 })
    Object.defineProperty(el, 'offsetTop', { get: () => rows().indexOf(el) * 60 })
    el.getBoundingClientRect = () => ({ top: rows().indexOf(el) * 60, bottom: rows().indexOf(el) * 60 + 50 }) as DOMRect
  }
  const drag = (name: string, from: number, to: number, end: () => void) => {
    const grip = button(name)
    fireEvent.pointerDown(grip, { pointerId: 1, button: 0, clientY: from })
    fireEvent.pointerMove(grip, { pointerId: 1, clientY: to })
    end()
  }
  drag('Move Shows', 325, 70, () => fireEvent.pointerUp(button('Move Shows'), { pointerId: 1, clientY: 70 }))
  expect(await names()).toEqual(['Continue watching', 'Shows', 'Just added', 'Top rated', 'Heists', 'Films'])
  drag('Move Shows', 85, 340, () => fireEvent.keyDown(document.body, { key: 'Escape' }))
  expect((await names())[1]).toBe('Shows')
  expect(ol).not.toHaveAttribute('data-dragging')
})

test('a row without titles says that Home hides it, and Reset order brings the default order back', async () => {
  open({ rowOrder: 'custom', customOrder: ['library:l2', 'row:continue', 'library:gone'] })
  const shows = await waitFor(() => { const row = button('Move Shows').closest('li')!; expect(row).toHaveTextContent('Library · No titles now, so Home hides it'); return row })
  expect(shows).toBe((await list()).firstElementChild)
  expect(button('Move Films').closest('li')).not.toHaveTextContent('No titles')
  expect(button('Move Heists')).toHaveAccessibleDescription('Collection in Films')
  expect(document.body).not.toHaveTextContent('gone')
  fireEvent.click(button('Reset order'))
  expect(await names()).toEqual(DEFAULT)
  expect(screen.queryByRole('button', { name: 'Reset order' })).toBeNull()
  expect((await list()).contains(document.activeElement)).toBe(true)
})

test('a failed save shows at its own setting', () => {
  open({ rowOrder: 'custom' })
  act(() => reportFailedSave('home', ['heroBanner']))
  expect(setting('hero').getByRole('alert')).toHaveTextContent('Couldn’t save that change.')
  expect(setting('row-order').queryByRole('alert')).toBeNull()
})

test('a list that does not load offers to try again', async () => {
  failLibraries = true
  open({ rowOrder: 'custom' })
  expect(await screen.findByText("Couldn't load your rows")).toBeInTheDocument()
  failLibraries = false
  fireEvent.click(screen.getByRole('button', { name: /again|retry/i }))
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
})

test('the pictures say what Home shows now, with the rows in the person\'s order', async () => {
  open({ rowOrder: 'custom', customOrder: ['library:l1', 'row:continue', 'row:just_added', 'row:top_rated', 'collection:c1', 'library:l2'] })
  await waitFor(() => expect(setting('row-order').getByRole('figure')).toHaveTextContent('The rows of Home in your own order: Films, Continue watching, Just added, Top rated, Heists, Shows.'))
  fireEvent.click(screen.getByRole('switch', { name: 'Hero banner' }))
  expect(setting('hero').getByRole('figure')).toHaveTextContent('Home without a banner: the first row is at the top.')
  // The part that this setting lights is gone, so nothing steps back.
  expect(document.querySelectorAll('[data-setting="hero"] [data-dim]')).toHaveLength(0)
  expect(document.querySelectorAll('[data-setting="row-continue"] [data-dim]').length).toBeGreaterThan(0)
  // One Home in all three: each picture draws the banner as it is.
  expect(document.querySelectorAll('.hp-banner[data-off]')).toHaveLength(3)
})
