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
const list = () => screen.findByRole('list', { name: 'Rows of Home' })
const names = async () => [...(await list()).querySelectorAll('.ro-name')].map((el) => el.textContent)
const button = (name: string) => screen.getByRole('button', { name })
const box = (name: string) => screen.getByRole('checkbox', { name: `${name} on Home` })
const MINE = ['library:l1', 'row:continue', 'row:just_added', 'row:top_rated', 'collection:c1', 'library:l2']
const DEFAULT = ['Continue Watching', 'Just Added', 'Top Rated', 'Heists', 'Films', 'Shows']

test('one list has every row that Home can show, by name, and all are on', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  for (const name of DEFAULT) expect(box(name)).toBeChecked()
  expect(setting('home-rows').getByText('6 of 6')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull()
  expect(document.querySelector('[data-setting="home-rows"]')).not.toHaveTextContent('Coming Soon')
})

test('the banner switch saves at once', () => {
  open()
  const hero = screen.getByRole('switch', { name: 'Hero Banner' })
  expect(hero).toBeChecked()
  fireEvent.click(hero)
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: false })
})

test('a row that is turned off keeps its place, and the tick saves no order', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  fireEvent.click(box('Just Added'))
  expect(box('Just Added')).not.toBeChecked()
  expect(await names()).toEqual(DEFAULT)
  expect(setting('home-rows').getByText('5 of 6')).toBeInTheDocument()
  expect(setting('home-rows').getByRole('figure')).toHaveTextContent('The rows of Home: Continue Watching, Top Rated, Heists, Films, Shows.')
  expect(readStored(HOME_LAYOUT)).toEqual({ shownRows: { 'row:just_added': false } })
  fireEvent.click(box('Just Added'))
  expect(setting('home-rows').getByRole('figure')).toHaveTextContent('The rows of Home: Continue Watching, Just Added, Top Rated, Heists, Films, Shows.')
})

test('a row that is off can be moved, and the move turns nothing on or off', async () => {
  open({ shownRows: { 'library:l1': false } })
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  fireEvent.click(button('Move Films up'))
  expect(await names()).toEqual(['Continue Watching', 'Just Added', 'Top Rated', 'Films', 'Heists', 'Shows'])
  expect(box('Films')).not.toBeChecked()
  expect(readStored(HOME_LAYOUT)?.shownRows).toEqual({ 'library:l1': false })
})

test('every row can be turned off', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  for (const name of DEFAULT) fireEvent.click(box(name))
  expect(setting('home-rows').getByText('0 of 6')).toBeInTheDocument()
  expect(setting('home-rows').getByRole('figure')).toHaveTextContent('Home with no rows.')
  expect(await names()).toEqual(DEFAULT)
})

test('the buttons for a screen reader move a row, and Tab does not stop on them', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  fireEvent.click(button('Move Shows up'))
  expect(await names()).toEqual(['Continue Watching', 'Just Added', 'Top Rated', 'Heists', 'Shows', 'Films'])
  for (const name of ['Move Shows up', 'Move Shows down']) expect(button(name)).toHaveAttribute('tabindex', '-1')
})

test('the up and down keys move a row, the focus goes with it, and the place is announced', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const grip = button('Move Films')
  grip.focus()
  for (let i = 0; i < 9; i++) fireEvent.keyDown(grip, { key: 'ArrowUp' })
  expect((await names())[0]).toBe('Films')
  expect(button('Move Films')).toHaveFocus()
  await waitFor(() => expect(screen.getAllByRole('status').map((s) => s.textContent)).toContain('Films: place 1 of 6.'))
  fireEvent.keyDown(grip, { key: 'ArrowDown' })
  expect((await names()).slice(0, 2)).toEqual(['Continue Watching', 'Films'])
  expect(readStored(HOME_LAYOUT)?.customOrder).toEqual(['row:continue', 'library:l1', 'row:just_added', 'row:top_rated', 'collection:c1', 'library:l2'])
})

test('a button at an end does nothing, keeps the focus and says that it is off', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  const up = button('Move Just Added up')
  up.focus()
  fireEvent.click(up)
  expect(button('Move Just Added up')).toHaveFocus()
  expect(button('Move Just Added up')).toHaveAttribute('aria-disabled', 'true')
  fireEvent.click(button('Move Just Added up'))
  expect((await names()).slice(0, 2)).toEqual(['Just Added', 'Continue Watching'])
})

test('a drag by the handle drops the row where the pointer is; Escape puts it back', async () => {
  open()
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
  expect(await names()).toEqual(['Continue Watching', 'Shows', 'Just Added', 'Top Rated', 'Heists', 'Films'])
  drag('Move Shows', 85, 340, () => fireEvent.keyDown(document.body, { key: 'Escape' }))
  expect((await names())[1]).toBe('Shows')
  expect(ol).not.toHaveAttribute('data-dragging')
})

test('the notes: a row that is on and has no titles says that Home hides it, and Continue Watching says what it keeps when it is off', async () => {
  open({ shownRows: { 'row:continue': false } })
  await waitFor(() => expect(box('Shows')).toHaveAccessibleDescription('Library · No titles now, so Home hides it'))
  expect(box('Films')).toHaveAccessibleDescription('Library')
  expect(button('Move Heists')).toHaveAccessibleDescription('Collection in Films')
  expect(box('Continue Watching')).toHaveAccessibleDescription('kownip still keeps your place in each title')
  fireEvent.click(box('Shows'))
  expect(box('Shows')).toHaveAccessibleDescription('Library')
})

test('Reset brings back the first order and turns every row on', async () => {
  open({ customOrder: ['library:l2', 'row:continue', 'library:gone'], shownRows: { 'library:l1': false } })
  await waitFor(async () => expect((await names())[0]).toBe('Shows'))
  expect(document.body).not.toHaveTextContent('gone')
  fireEvent.click(button('Reset'))
  expect(await names()).toEqual(DEFAULT)
  for (const name of DEFAULT) expect(box(name)).toBeChecked()
  expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull()
  expect((await list()).contains(document.activeElement)).toBe(true)
})

test('Reset is there for a tick alone', async () => {
  open()
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
  fireEvent.click(box('Top Rated'))
  expect(button('Reset')).toBeInTheDocument()
  fireEvent.click(box('Top Rated'))
  expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull()
})

test('a failed save shows at its own setting', () => {
  open()
  act(() => reportFailedSave('home', ['heroBanner']))
  expect(setting('hero').getByRole('alert')).toHaveTextContent('Couldn’t save that change.')
  expect(setting('home-rows').queryByRole('alert')).toBeNull()
  act(() => reportFailedSave('home', ['shownRows']))
  expect(setting('home-rows').getByRole('alert')).toBeInTheDocument()
})

test('a list that does not load offers to try again', async () => {
  failLibraries = true
  open()
  expect(await screen.findByText("Couldn't load your rows")).toBeInTheDocument()
  failLibraries = false
  fireEvent.click(screen.getByRole('button', { name: /again|retry/i }))
  await waitFor(async () => expect(await names()).toEqual(DEFAULT))
})

test('the pictures say what Home shows now, with the rows in the person\'s order', async () => {
  open({ customOrder: MINE, shownRows: { 'row:top_rated': false } })
  await waitFor(() => expect(setting('home-rows').getByRole('figure')).toHaveTextContent('The rows of Home: Films, Continue Watching, Just Added, Heists, Shows.'))
  fireEvent.click(screen.getByRole('switch', { name: 'Hero Banner' }))
  expect(setting('hero').getByRole('figure')).toHaveTextContent('Home without a banner: the first row is at the top.')
  // The part that this setting lights is gone, so nothing steps back.
  expect(document.querySelectorAll('[data-setting="hero"] [data-dim]')).toHaveLength(0)
  // One Home in both: each picture draws the banner as it is.
  expect(document.querySelectorAll('.hp-banner[data-off]')).toHaveLength(2)
})
