import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryObserver } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PosterGrid, writeStored } from '@kow/shared'
import { markedWatched, watchChanged } from '../changed'
import { LAYOUT } from '../preferences/plan'
import { TabSection } from '../preferences/PreferenceTabs'
import { BADGE_CHOICES, DEFAULT_BADGES, badgesOf, parseBadges, parseFacts, settingsIn, type BadgeFacts, type BadgeSettings } from './model'
import { BadgeNames, PosterBadges } from './PosterBadges'

const NOW = Date.parse('2026-12-23T12:00:00Z')
const LATER = '2026-12-30T00:00:00Z'
const FACTS: BadgeFacts = {
  resolution: '2160p', hdr: 'dolby_vision', audio: 'atmos', multi_audio: true, rating: { source: 'tmdb', value: 8 }, content_rating: 'TV-MA', status: 'ended', unwatched: 3, new_until: LATER,
}
const all: BadgeSettings = { ...DEFAULT_BADGES, show: ['new', 'unwatched', 'resolution', 'hdr', 'audio', 'rating', 'content_rating', 'status', 'multi_audio'] }
const texts = (facts: BadgeFacts, settings = DEFAULT_BADGES) => badgesOf(facts, settings, NOW).map((badge) => badge.text)

beforeEach(() => localStorage.clear())
afterEach(() => { cleanup(); vi.useRealTimers() })

test('the first settings show quality, unwatched episodes and new, in that order', () => {
  expect(texts(FACTS)).toEqual(['4K', '3', 'New'])
})

test('the badges follow the chosen order, and say their source and unit to a screen reader', () => {
  expect(texts(FACTS, all)).toEqual(['New', '3', '4K', 'DV', 'Atmos', '8.0', 'TV-MA', 'Ended', 'Multi'])
  expect(badgesOf(FACTS, all, NOW).map((badge) => badge.label)).toEqual([
    'new', '3 unwatched episodes', '4K', 'Dolby Vision', 'Dolby Atmos', '8.0 on TMDB', 'rated TV-MA', 'series ended', 'several audio languages'])
})

test('what the server does not know, and what is over, has no badge', () => {
  expect(texts({}, all)).toEqual([])
  expect(texts({ unwatched: 0, new_until: '2026-12-23T11:59:59Z' }, all)).toEqual([])
  expect(texts({ unwatched: 240 }, all)).toEqual(['99+'])
  expect(texts(FACTS, { ...all, enabled: false })).toEqual([])
  expect(badgesOf({ unwatched: 1 }, all, NOW)[0]!.label).toBe('1 unwatched episode')
  // A source this client does not know keeps the name that moss gives.
  expect(badgesOf({ rating: { source: 'letterboxd', value: 4 } }, all, NOW)[0]!.label).toBe('4.0 on letterboxd')
})

test('the parts of saved choices that do not fit are left out', () => {
  expect(parseBadges({ show: ['new', 'year', 'new'], corner: 'middle', look: 'light' })).toEqual({ show: ['new'], look: 'light' })
  expect(parseBadges({ enabled: false, show: 'all' })).toEqual({ enabled: false })
  expect(parseBadges([])).toBeUndefined()
  expect(parseFacts({ ...FACTS })).toEqual(FACTS)
  for (const bad of [{ resolution: '8k' }, { rating: { value: 3 } }, { unwatched: '3' }, { hdr: 'toString' }, null]) expect(parseFacts(bad)).toBeUndefined()
})

test('a card is named by its title first, then by its badges, and the picture of them is not read', () => {
  writeStored(BADGE_CHOICES, { ...DEFAULT_BADGES, show: ['resolution', 'unwatched'], corner: 'bottom-left', look: 'light' })
  render(<MemoryRouter><PosterGrid label="Films" items={[
    { id: 'a', title: 'Dark', detail: '2017', href: '/title/a', badges: <PosterBadges facts={FACTS} />, badgeNames: <BadgeNames facts={FACTS} /> },
    { id: 'b', title: 'Plain', href: '/title/b', badges: <PosterBadges facts={{}} />, badgeNames: <BadgeNames facts={{}} /> },
  ]} /></MemoryRouter>)
  const card = screen.getByRole('link', { name: /^Dark\s*2017\s*4K, 3 unwatched episodes$/ })
  const layer = card.querySelector('.pb')!
  expect(layer).toHaveAttribute('aria-hidden', 'true')
  expect(layer).toHaveAttribute('data-corner', 'bottom-left')
  expect(layer).toHaveAttribute('data-look', 'light')
  expect(screen.getByRole('link', { name: 'Plain' }).querySelector('.pb')).toBeNull()
})

/* ---- the settings ---- */

const settings = () => render(<MemoryRouter><TabSection tab={LAYOUT.find((tab) => tab.id === 'library')!} /></MemoryRouter>)
const shown = () => [...document.querySelectorAll('.bdg-card')].map((card) => [...card.querySelectorAll('.pb-badge')].map((badge) => badge.textContent))
const order = () => [...document.querySelectorAll('[data-badge-row][data-on]')].map((row) => row.getAttribute('data-badge-row'))
const saved = () => JSON.parse(localStorage.getItem('kow.badges')!) as BadgeSettings

test('the preview draws a film and a series with the badges of the real cards, and follows each change', () => {
  settings()
  expect(shown()).toEqual([['4K', 'New'], ['1080p', '12', 'New']])
  fireEvent.click(screen.getByRole('switch', { name: 'Star Rating' }))
  expect(shown()).toEqual([['4K', 'New', '8.4'], ['1080p', '12', 'New', '7.9']])
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Badge Style' })).getByRole('radio', { name: 'Light' }))
  fireEvent.click(within(screen.getByRole('radiogroup', { name: 'Badge Position' })).getByRole('radio', { name: 'Bottom Left' }))
  for (const layer of document.querySelectorAll('.bdg-card .pb')) {
    expect(layer).toHaveAttribute('data-look', 'light')
    expect(layer).toHaveAttribute('data-corner', 'bottom-left')
  }
  expect(screen.getByText('The poster of a film: 4K, new, 8.4 on TMDB. The poster of a series: 1080p, 12 unwatched episodes, new, 7.9 on TMDB.')).toBeInTheDocument()
  // Only what the person chose is kept: the switch above the badges has its default.
// Home has a switch of its own, and stays as it was.
  expect(saved()).toEqual({ ratingIn: { home: false }, show: ['resolution', 'unwatched', 'new', 'rating'], corner: 'bottom-left', look: 'light' })
  // The two other settings of the group are not built.
  expect(screen.getByRole('switch', { name: 'Watched and Progress Overlay' })).toBeDisabled()
})

test('the buttons move a badge, say its new place and keep the focus', () => {
  settings()
  const down = screen.getByRole('button', { name: 'Move Quality down' })
  down.focus()
  fireEvent.click(down)
  expect(order()).toEqual(['unwatched', 'resolution', 'new'])
  expect(screen.getByText('Quality is now 2 of 3.')).toHaveAttribute('role', 'status')
  expect(screen.getByRole('button', { name: 'Move Quality down' })).toHaveFocus()
  fireEvent.click(screen.getByRole('button', { name: 'Move Quality down' }))
  // The last one goes no further, and its button keeps the focus.
  fireEvent.click(screen.getByRole('button', { name: 'Move Quality down' }))
  expect(order()).toEqual(['unwatched', 'new', 'resolution'])
  expect(screen.getByRole('button', { name: 'Move Quality down' })).toHaveFocus()
  expect(screen.getByRole('button', { name: 'Move Quality down' })).toHaveAttribute('aria-disabled', 'true')
})

test('a switch leaves its row where it is, and the badge goes to its place in the list', () => {
  settings()
  const all = () => [...document.querySelectorAll('[data-badge-row]')].map((row) => row.getAttribute('data-badge-row'))
  const before = all()
  for (const name of ['Unwatched Episodes', 'Star Rating', 'Age Rating', 'Unwatched Episodes']) {
    fireEvent.click(screen.getByRole('switch', { name }))
    expect(all()).toEqual(before)
  }
  expect(saved().show).toEqual(before.filter((id) => ['resolution', 'unwatched', 'new', 'rating', 'content_rating'].includes(id!)))
  // The badge above it is off: it goes past that one.
  fireEvent.click(screen.getByRole('switch', { name: 'Unwatched Episodes' }))
  fireEvent.click(screen.getByRole('button', { name: 'Move New up' }))
  expect(all().slice(0, 3)).toEqual(['new', 'unwatched', 'resolution'])
  // A change from somewhere else puts the ones that are on first.
  act(() => writeStored(BADGE_CHOICES, { ...DEFAULT_BADGES, show: ['hdr', 'new'] }))
  expect(all().slice(0, 3)).toEqual(['hdr', 'new', 'resolution'])
})

test('a run of clicks on one spot moves one badge', () => {
  settings()
  const spot = { clientX: 600, clientY: 300 }
  fireEvent.click(screen.getByRole('button', { name: 'Move New up' }), { detail: 1, ...spot })
  fireEvent.click(screen.getByRole('button', { name: 'Move Unwatched Episodes up' }), { detail: 2, ...spot }) // it is under the pointer now
  expect(order()).toEqual(['new', 'resolution', 'unwatched'])
})

test('off hides every badge and keeps the choice; reset puts all of it back', () => {
  settings()
  const reset = screen.getByRole('button', { name: 'Reset Badges' })
  expect(reset).toBeDisabled()
  fireEvent.click(screen.getByRole('switch', { name: 'New' }))
  fireEvent.click(screen.getByRole('switch', { name: 'Badges' }))
  expect(shown()).toEqual([[], []])
  expect(screen.getByRole('switch', { name: 'Quality' })).toBeDisabled()
  expect(saved()).toMatchObject({ enabled: false, show: ['resolution', 'unwatched'] })
  fireEvent.click(reset)
  expect(saved()).toEqual(DEFAULT_BADGES)
  expect(shown()).toEqual([['4K', 'New'], ['1080p', '12', 'New']])
})

test('a change on another device shows at once', () => {
  render(<PosterBadges facts={FACTS} />)
  act(() => writeStored(BADGE_CHOICES, { ...DEFAULT_BADGES, show: ['hdr'] }))
  expect([...document.querySelectorAll('.pb-badge')].map((badge) => badge.textContent)).toEqual(['DV'])
})

/* ---- the counts after watching ---- */

test('watching something makes every list with posters old', () => {
  const client = new QueryClient()
  const keys = [['row', 'just_added'], ['home-deferred-row', 's', 'library', 'l1'], ['library-all', 'l1', 'title'], ['library-recent', 'l1', 12], ['more-titles', 'l1'], ['search', 'dune']]
  for (const key of [...keys, ['library-genres', 'l1']]) client.setQueryData(key, {})
  watchChanged(client)
  for (const key of keys) expect(client.getQueryState(key)?.isInvalidated, key.join('/')).toBe(true)
  expect(client.getQueryState(['library-genres', 'l1'])?.isInvalidated).toBe(false)
})

test('a mark reads the lists on show again at once; a save of the player does not', async () => {
  const client = new QueryClient()
  const read = vi.fn(async () => ({}))
  const stop = new QueryObserver(client, { queryKey: ['library-all', 'l1'], queryFn: read, staleTime: 60_000 }).subscribe(() => {})
  await vi.waitFor(() => expect(client.getQueryState(['library-all', 'l1'])?.status).toBe('success'))
  watchChanged(client)
  await Promise.resolve()
  expect(read).toHaveBeenCalledTimes(1)
  markedWatched(client)
  await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(2))
  stop()
})

test('the star rating has its own switch in Discover and on Home', () => {
  const shows = (settings: BadgeSettings, place?: 'discover' | 'home') => settingsIn(settings, place).show.includes('rating')
  // On in Discover until the person turns it off; Home goes by the other posters until they set it.
  expect([shows(DEFAULT_BADGES), shows(DEFAULT_BADGES, 'discover'), shows(DEFAULT_BADGES, 'home')]).toEqual([false, true, false])
  expect(shows(all, 'home')).toBe(true)
  const own = { ...all, ratingIn: { discover: false, home: false } }
  expect([shows(own), shows(own, 'discover'), shows(own, 'home')]).toEqual([true, false, false])
  expect(settingsIn(DEFAULT_BADGES, 'discover').show[0]).toBe('rating')
  expect(parseBadges({ ratingIn: { discover: false, home: 'yes', library: true } })).toEqual({ ratingIn: { discover: false } })
})
