import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation, useNavigate } from 'react-router'
import { PlayerProvider } from './PlayerHost'
import { attachPlayback } from './engine'
import { loadItemAudio, loadSubtitle, reportPlayback, requestPlayback, stopPlayback, type SavedAudio } from '../title/playback'
import { useLoadingId, useRawPlay } from './context'
import { StageSlot } from './stage'
import { useState } from 'react'
import { loadEpisode, loadFiles, loadSeries, loadSeriesEpisodes, loadTitle } from '../queries/titleCalls'
import { ApiError, Drawer, NetworkError, ToastProvider, serverInfoKeys } from '@kow/shared'
import { SyncContext, type RoomSync } from './transport'
import { WatchPartyContext, type WatchParty } from '../watch-party/useWatchParty'
import { PageFarewell } from '../watch-party/PlayerWatchParty'
import { makeWatchParty, makeMember, makeRoom } from '../watch-party/testing'
import { Clock } from '../watch-party/clock'
import { Driver } from '../watch-party/driver'
import type { PlaybackSegment } from './segments'
import { DOUBLE_TAP_MS, TALLY_MS, TAP_ACT_MS } from './host/constants'

const NO_SEGMENTS: PlaybackSegment[] = []

const farewellState = vi.hoisted(() => ({ text: null as string | null, auto: false, room: null as string | null, claim: vi.fn(), release: vi.fn() }))
vi.mock('../watch-party/session', async (importOriginal) => {
  const real = await importOriginal<typeof import('../watch-party/session')>()
  return {
    ...real,
    useWatchPartySession: () => ({
      ...real.useWatchPartySession(),
      entered: farewellState.auto ? { id: 'r1', auto: true } : farewellState.room ? { id: farewellState.room } : null,
      claim: farewellState.claim,
      release: farewellState.release,
      farewell: farewellState.text,
    }),
  }
})
const pgs = vi.hoisted(() => ({ made: [] as { canvas: HTMLCanvasElement; buffer?: ArrayBuffer; disposed: boolean }[], fail: false }))
vi.mock('libpgs', () => ({
  PgsRenderer: class {
    entry: { canvas: HTMLCanvasElement; buffer?: ArrayBuffer; disposed: boolean }
    constructor(options: { canvas: HTMLCanvasElement }) { this.entry = { canvas: options.canvas, disposed: false }; pgs.made.push(this.entry) }
    loadFromBuffer(buffer: ArrayBuffer) { this.entry.buffer = buffer; return pgs.fail ? Promise.reject(new Error('Invalid magic number!')) : Promise.resolve() }
    renderAtTimestamp() {}
    dispose() { this.entry.disposed = true }
  },
}))
vi.mock('./engine', async (importOriginal) => ({ ...(await importOriginal<typeof import('./engine')>()), attachPlayback: vi.fn(() => () => {}) }))
vi.mock('../queries/titleCalls', () => ({
  loadFiles: vi.fn(async () => ({ files: [] })),
  loadSeries: vi.fn(async () => ({ title: 'Show', seasons: [] })),
  loadEpisode: vi.fn(async () => ({ id: 'e1', series_id: 's1', season_id: 'z1', season_number: 1, number: 1, title: 'One', files: [] })),
  loadSeriesEpisodes: vi.fn(async () => ({ seasons: [], items: [] })),
  loadTitle: vi.fn(async () => ({ kind: 'movie', movie: { id: 'm1', title: 'Film', files: [] } })),
}))
vi.mock('../title/playback', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../title/playback')>()),
  requestPlayback: vi.fn(async () => ({ url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 }, next_episode: null, next_missing: null })),
  loadSubtitle: vi.fn(async () => null),
  loadItemAudio: vi.fn(async () => null),
  saveProgress: vi.fn(async () => ({})),
  reportPlayback: vi.fn(async () => undefined),
  stopPlayback: vi.fn(async () => undefined),
}))

const NEXT = { id: 'e2', series_id: 's1', season_id: 'z1', season_number: 1, number: 2, title: 'Two', skipped: [] }
const MISSING = { id: 'e4', season_number: 1, number: 4, title: 'Four' }
/** What moss says with the stream of every item this test plays. */
const answerWith = (more: object) => vi.mocked(requestPlayback).mockImplementation(async () => ({ url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 }, next_episode: null, next_missing: null, ...more }) as never)

// The timings of PlayerHost.tsx: TURN_MS 1100, then CLOSE_MS + 300 (220 + 300), then FADE_MS 220.
const TURN_MS = 1100, CLOSE_MS = 220, FADE_MS = 220
const HOLD_MS = 300

interface Fake { paused: boolean; currentTime: number; duration: number; readyState: number; volume: number; muted: boolean }
const state = new WeakMap<HTMLMediaElement, Fake>()
const fake = (el: HTMLMediaElement) => {
  let s = state.get(el)
  if (!s) { s = { paused: true, currentTime: 0, duration: NaN, readyState: 0, volume: 1, muted: false }; state.set(el, s) }
  return s
}
let playResults: ('ok' | 'reject')[] = []
let playMock: ReturnType<typeof vi.fn>
let pauseMock: ReturnType<typeof vi.fn>
const saved: Record<string, PropertyDescriptor | undefined> = {}
const proto = HTMLMediaElement.prototype
const patch = (name: string, desc: PropertyDescriptor) => { saved[name] = Object.getOwnPropertyDescriptor(proto, name); Object.defineProperty(proto, name, { configurable: true, ...desc }) }

function installMedia() {
  for (const k of ['paused', 'readyState']) patch(k, { get(this: HTMLMediaElement) { return fake(this)[k as 'paused' | 'readyState'] } })
  patch('textTracks', { get() { return Object.assign(new EventTarget(), { length: 0 }) } })
  patch('buffered', { get() { return { length: 0, start: () => 0, end: () => 0 } } })
  for (const k of ['currentTime', 'duration', 'volume', 'muted'] as const) {
    patch(k, { get(this: HTMLMediaElement) { return fake(this)[k] }, set(this: HTMLMediaElement, v: never) { if (k !== 'duration') (fake(this)[k] as unknown) = v } })
  }
  playMock = vi.fn(function (this: HTMLMediaElement) {
    const next = playResults.shift() ?? 'ok'
    if (next === 'reject') return Promise.reject(new DOMException('', 'NotAllowedError'))
    fake(this).paused = false
    this.dispatchEvent(new Event('play')); this.dispatchEvent(new Event('playing'))
    return Promise.resolve()
  })
  pauseMock = vi.fn(function (this: HTMLMediaElement) { fake(this).paused = true; this.dispatchEvent(new Event('pause')) })
  patch('play', { value: playMock, writable: true })
  patch('pause', { value: pauseMock, writable: true })
}
function restoreMedia() {
  for (const [k, d] of Object.entries(saved)) { if (d) Object.defineProperty(proto, k, d); else delete (proto as unknown as Record<string, unknown>)[k] }
}

/** Every media query answers `on` (so a phone), and reduced motion is the same. */
const reduce = (on: boolean) => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: on, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, onchange: null, dispatchEvent: () => false }))
  document.documentElement.toggleAttribute('data-reduced-motion', on)
}
/**
 * Runs the clock `ms` ms forward, from timer to timer, and stops at exactly `ms`. React must render between two timers,
 * or a timer that an effect sets would start late. So each timer runs in an act of its own, and an act at the current
 * time comes first, for the work that a promise started. The cost is a few acts per timer, not one act per ms: a test
 * that costs one act per ms is too slow on a busy machine, and then hits the test timeout.
 */
const advance = async (ms: number) => {
  const end = Date.now() + ms
  // A timer at `end`, so that the next timer is never after `end`.
  const stop = setTimeout(() => {}, ms)
  try {
    await act(() => vi.advanceTimersByTimeAsync(0))
    while (Date.now() < end) {
      await act(() => vi.advanceTimersToNextTimerAsync())
      await act(() => vi.advanceTimersByTimeAsync(0))
    }
  } finally {
    clearTimeout(stop)
  }
}
/**
 * Runs the clock from timer to timer until `done` holds, and fails after `limit` ms of fake time. One act per timer,
 * so React renders between two timers as with `advance`. Setup only: a test of a timing uses `advance`, which stops
 * at an exact time.
 */
const advanceUntil = async (done: () => boolean, limit: number) => {
  const end = Date.now() + limit
  while (!done()) {
    if (vi.getTimerCount() === 0) throw new Error('not done, and no timer is left to run')
    await act(() => vi.advanceTimersToNextTimerAsync())
    if (!done() && Date.now() > end) throw new Error(`not done after ${limit} ms of fake time`)
  }
}
const video = () => document.querySelector('video')!
/** Longer than the controls' idle time, so they hide while the picture plays. */
const IDLE_WAIT = 4000
const fire = (el: Element, type: string) => act(() => { el.dispatchEvent(new Event(type)) })
const setTime = (el: HTMLMediaElement, t: number, duration = 600) => { fake(el).duration = duration; el.currentTime = t }
const root = () => screen.getByLabelText('Player')
const key = (k: string) => fireEvent.keyDown(root(), { key: k })
const mockVideoRect = () => {
  video().getBoundingClientRect = () => ({ left: 0, width: 1000, top: 0, right: 1000, bottom: 500, height: 500, x: 0, y: 0, toJSON() {} })
}
const tapVideo = (pointerType: 'mouse' | 'touch', clientX: number) => {
  fireEvent.pointerDown(video(), { pointerType, pointerId: pointerType === 'touch' ? 2 : 1, clientX })
  fireEvent.click(video(), { clientX })
}

/** Shows the route, so a test can see where the player went. */
function Where() { const l = useLocation(); return <><output data-testid="where">{l.pathname}</output><output data-testid="loading">{useLoadingId()}</output></> }
async function open(path = '/watch/m1?title=Movie', sync: RoomSync | null = null, watchParty: WatchParty | null = null, before: string[] = [], acquisition?: boolean) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  if (acquisition !== undefined) client.setQueryData(serverInfoKeys.all, { acquisition })
  render(
    <QueryClientProvider client={client}>
      <WatchPartyContext.Provider value={watchParty}>
        <SyncContext.Provider value={sync}>
          <MemoryRouter initialEntries={[...before, path]} initialIndex={before.length}><PlayerProvider><Where /></PlayerProvider></MemoryRouter>
        </SyncContext.Provider>
      </WatchPartyContext.Provider>
    </QueryClientProvider>,
  )
  await advance(0)
  return client
}
/** The whole opening, in the slow (not reduced) timings, and a little more. */
const OPENING_MS = TURN_MS + CLOSE_MS + 300 + FADE_MS + HOLD_MS + 20
/** Open and run the whole intro until the picture plays and the opening button is gone. */
async function opened(path?: string, watchParty: WatchParty | null = null, before: string[] = []) {
  await open(path, null, watchParty, before)
  await fire(video(), 'loadeddata')
  // A cheap query: this runs once per fake millisecond.
  await advanceUntil(() => !document.querySelector('.pl')!.hasAttribute('data-opening'), OPENING_MS)
}

beforeEach(() => {
  vi.useFakeTimers()
  playResults = []
  installMedia()
  reduce(true)
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null)
  vi.mocked(attachPlayback).mockClear()
  vi.mocked(requestPlayback).mockClear()
  vi.mocked(reportPlayback).mockClear()
  vi.mocked(stopPlayback).mockClear()
  answerWith({})
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  restoreMedia()
})

describe('PlayerHost', () => {

  it('keeps controls visible after buffering into the opening play button, and mounting menus does not hold them open past idle', async () => {
    reduce(false)
    await open()
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    expect(root()).toHaveAttribute('data-up')
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    expect(root()).not.toHaveAttribute('data-up')
  })

  it('turns the opening Play button into Pause in place: it never spins away and comes back', async () => {
    reduce(false)
    await open()
    await fire(video(), 'loadeddata')
    // Every change of the opening and of the controls' state from the first frame of the opening on.
    const opening: (string | null)[] = []
    const up: boolean[] = []
    const watch = new MutationObserver((records) => records.forEach((r) => {
      if (r.attributeName === 'data-opening') opening.push(root().getAttribute('data-opening'))
      else up.push(root().hasAttribute('data-up'))
    }))
    watch.observe(root(), { attributes: true, attributeFilter: ['data-opening', 'data-up'] })
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    expect(root()).toHaveAttribute('data-up')
    expect(screen.getByRole('button', { name: 'Pause' })).toBeTruthy()
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    watch.disconnect()
    expect(opening).toEqual([null]) // one step: the Play button, then Pause; no bounce-out phase in between
    expect(up).toEqual([false]) // up all through the opening, then only the idle hide
  })

  describe('the saved tracks', () => {
    const track = (type: string, number: number, language: string, codec = 'webvtt') => ({ type, number, language, codec, default: false, forced: false })
    const file = { id: 'f1', playable: true, tracks: [track('audio', 1, 'en', 'aac'), track('audio', 2, 'de', 'aac'), track('subtitle', 1, 'en'), track('subtitle', 2, 'de')] }
    const asked = () => vi.mocked(requestPlayback).mock.calls.map(([, choice]) => ({ subtitle: choice?.subtitle, audio: choice?.audio }))
    beforeEach(() => { vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [file] } as never) })
    afterEach(() => {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
      vi.mocked(loadSubtitle).mockResolvedValue(null)
      vi.mocked(loadItemAudio).mockResolvedValue(null)
    })

    it('the stream waits for both choices and the file, then starts once with them', async () => {
      let answer: (v: SavedAudio) => void = () => {}
      vi.mocked(loadSubtitle).mockResolvedValue({ pick: { track: 2 }, fileId: 'f1' })
      vi.mocked(loadItemAudio).mockReturnValue(new Promise((r) => { answer = r }))
      await open()
      await advance(50)
      expect(asked()).toEqual([])
      answer({ language: 'de' })
      await advance(50)
      expect(asked()).toEqual([{ subtitle: { track: 2, fileId: 'f1' }, audio: { language: 'de' } }])
    })

    it('a saved audio track of this file is asked by its number; one of another file falls back to its language', async () => {
      vi.mocked(loadItemAudio).mockResolvedValue({ language: 'de', track: { number: 2, fileId: 'f1' } })
      await open()
      await advance(50)
      expect(asked()).toEqual([{ subtitle: undefined, audio: { track: 2, fileId: 'f1' } }])
      cleanup()
      vi.mocked(requestPlayback).mockClear()
      vi.mocked(loadItemAudio).mockResolvedValue({ language: 'de', track: { number: 2, fileId: 'f0' } })
      await open()
      await advance(50)
      expect(asked()).toEqual([{ subtitle: undefined, audio: { language: 'de' } }])
    })

    it('the track in the address wins over the saved one', async () => {
      vi.mocked(loadSubtitle).mockResolvedValue({ pick: { track: 2 }, fileId: 'f1' })
      await open('/watch/m1?title=Movie&file=f1&subtitle=track:1')
      await advance(50)
      expect(asked()).toEqual([{ subtitle: { track: 1, fileId: 'f1' }, audio: undefined }])
    })
  })

  it('reports a failure and stops the session through the controller it builds', async () => {
    answerWith({ session_id: 's9' })
    await open()
    await fire(video(), 'error')
    expect(reportPlayback).toHaveBeenCalledTimes(1)
    expect(reportPlayback).toHaveBeenCalledWith('s9', expect.objectContaining({ first_frame: false, error: expect.objectContaining({ message: expect.any(String) }) }))
    expect(stopPlayback).not.toHaveBeenCalled()
    cleanup()
    expect(stopPlayback).toHaveBeenCalledWith('s9')
  })

  it('a playback error can be reported: the report names the title and what the player knows', async () => {
    await opened()
    Object.defineProperty(video(), 'error', { configurable: true, value: { code: 3, message: 'PIPELINE_ERROR_DECODE' } })
    await fire(video(), 'error')
    expect(screen.getByRole('heading', { name: "Can't play this" })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Report Problem' }))
    fireEvent.click(screen.getByRole('button', { name: 'View Report' }))
    const report = document.querySelector('.error-report')!.textContent!
    expect(report).toContain('item: m1')
    expect(report).toContain('title: Movie')
    expect(report).toContain('browser said: Media error 3: PIPELINE_ERROR_DECODE')
    expect(report).toContain('stream: mode remux')
    expect(report).toContain('stream path: /stream/a.m3u8')
  })

  describe('a stream that cannot start', () => {
    const refuse = (err: Error) => vi.mocked(requestPlayback).mockImplementation(async () => { throw err })
    const notFound = () => new ApiError(404, 'not_found', 'item not found')

    it('a title that is not there or not allowed: no name, no Retry, no report', async () => {
      refuse(notFound())
      await open('/watch/m1')
      expect(screen.getByRole('alert')).toHaveTextContent('This title is not available to you, or it was removed.')
      expect(screen.queryByText('Playing')).toBeNull()
      expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
      expect(screen.queryByRole('button', { name: 'Report Problem' })).toBeNull()
      expect(screen.getByRole('button', { name: 'Close' })).toBeInTheDocument()
    })

    it('a server that cannot be reached: Retry and the report are there', async () => {
      refuse(new NetworkError('x'))
      await open('/watch/m1')
      expect(screen.getByRole('alert')).toHaveTextContent("The server can't be reached.")
      expect(screen.getByRole('button', { name: 'Report Problem' })).toBeInTheDocument()
      answerWith({})
      fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
      await advance(0)
      expect(screen.queryByRole('alert')).toBeNull()
    })

    it.each([['the title is not there', notFound()], ['the server is down', new NetworkError('x')]])('leaving it ends it, also by the browser (%s)', async (_, err) => {
      refuse(err)
      await open('/watch/m1', null, null, ['/title/m9'])
      vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
      fireEvent.click(screen.getByRole('button', { name: 'Minimise to a Small Window' }))
      await advance(0)
      expect(screen.getByTestId('where').textContent).toBe('/title/m9')
      expect(document.querySelector('.pl')).toBeNull()
    })

    it('a stream that broke after its start stays in the corner, with Retry', async () => {
      await opened('/watch/m1?title=Movie', null, ['/title/m9'])
      vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
      Object.defineProperty(video(), 'error', { configurable: true, value: { code: 2, message: '' } })
      await fire(video(), 'error')
      fireEvent.click(screen.getByRole('button', { name: 'Minimise to a Small Window' }))
      await advance(0)
      expect(root()).toHaveAttribute('data-mode', 'mini')
      expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument()
    })

    it("a member of a room asks with the room's pass, for the room's title only", async () => {
      const room = makeWatchParty({ room: makeRoom({ item_id: 'm1', host: 'u1' }), memberId: 'u2:d2', members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })] })
      farewellState.room = 'r1'
      try {
        await open('/watch/m1?title=Movie', null, room)
        expect(vi.mocked(requestPlayback).mock.lastCall).toEqual(['m1', expect.objectContaining({ room: 'r1' })])
        cleanup()
        await open('/watch/m2?title=Other', null, room)
        expect(vi.mocked(requestPlayback).mock.lastCall).toEqual(['m2', expect.not.objectContaining({ room: 'r1' })])
      } finally { farewellState.room = null }
    })
  })

  it('the keys work after the control that had the focus goes away (Retry), and only for the full player', async () => {
    vi.mocked(requestPlayback).mockImplementationOnce(async () => { throw new ApiError(500, 'internal', 'x') })
    await open('/watch/m1?title=Movie', null, null, ['/title/m9'])
    const retry = screen.getByRole('button', { name: 'Retry' })
    retry.focus()
    fireEvent.click(retry)
    await advance(0)
    expect(document.body).toHaveFocus() // the button is gone
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    expect(video().paused).toBe(false)
    const press = (k: string) => fireEvent.keyDown(document.activeElement!, { key: k })
    press(' ')
    expect(video().paused).toBe(true)
    expect(root()).toHaveFocus()
    press(' ')
    expect(video().paused).toBe(false) // once for each press
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
    press('i')
    await advance(0)
    expect(root()).toHaveAttribute('data-mode', 'mini')
    fireEvent.keyDown(document.body, { key: ' ' })
    expect(video().paused).toBe(false) // the page's own key
  })

  it('shows the room farewell in the player', async () => {
    try {
      await opened()
      expect(screen.queryByText('The room ended.')).toBeNull()
      farewellState.text = 'The room ended.' // the host ends the room while this viewer watches
      await fire(video(), 'pause') // any render of the player picks it up (a timeupdate draws only the seek bar)
      expect(screen.getByText('The room ended.')).toBeInTheDocument()
    } finally { farewellState.text = null }
  })

  it.each(['playing', 'paused'])('opened from the corner and minimised again during the loading screen, the opening ends there and the film is %s as before', async (was) => {
    reduce(false)
    await opened()
    fake(video()).readyState = 4
    if (was === 'paused') key('k')
    key('i')
    await advance(1000)
    fireEvent.click(screen.getByRole('button', { name: 'Open Player' }))
    await advance(100)
    key('i')
    expect(root()).toHaveAttribute('data-mode', 'mini')
    expect(root()).toHaveAttribute('data-locked')
    expect(video().paused).toBe(true) // held behind the loading screen
    await advance(OPENING_MS)
    expect(root()).not.toHaveAttribute('data-opening')
    expect(root()).not.toHaveAttribute('data-locked')
    expect(video().paused).toBe(was === 'paused')
    fireEvent.click(screen.getByRole('button', { name: was === 'paused' ? 'Play' : 'Pause' }))
    expect(video().paused).toBe(was !== 'paused')
  })

  it('opened from the corner while the film still loads there, the loading screen ends', async () => {
    reduce(false)
    await open()
    key('i')
    await advance(TURN_MS + 10) // the corner has had the least time of a loading screen
    expect(root()).toHaveAttribute('data-mode', 'mini')
    fireEvent.click(screen.getByRole('button', { name: 'Open Player' }))
    await fire(video(), 'loadeddata')
    await advance(TURN_MS - 10)
    expect(root()).toHaveAttribute('data-boot') // the page's own screen has its time too
    await advance(OPENING_MS)
    expect(root()).not.toHaveAttribute('data-boot')
    expect(root()).not.toHaveAttribute('data-opening')
    expect(video().paused).toBe(false)
  })

  it('toggles with Space and K once the opening is gone, and not before', async () => {
    reduce(false) // with reduced motion the opening ends at once
    await open()
    await fire(video(), 'loadeddata')
    key(' '); key('k') // the loading screen is up
    expect(playMock).not.toHaveBeenCalled()
    expect(pauseMock).toHaveBeenCalledTimes(1) // only the intro's own hold
    await advance(TURN_MS + CLOSE_MS + 300 + FADE_MS + 10)
    expect(playMock).toHaveBeenCalledTimes(1)
    key(' ') // the opening button is still up
    expect(pauseMock).toHaveBeenCalledTimes(1)
    await advance(HOLD_MS + 10)
    key(' ')
    expect(pauseMock).toHaveBeenCalledTimes(2)
    expect(video().paused).toBe(true)
    key('k')
    expect(playMock).toHaveBeenCalledTimes(2)
    expect(video().paused).toBe(false)
  })

  it('Esc asks before it closes the player: focus starts on Close, the arrows reach Cancel, Esc cancels', async () => {
    await opened('/watch/m1?title=Movie', null, ['/title/m1'])
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
    key('Escape')
    const dialog = () => screen.queryByRole('alertdialog', { name: 'Close the player?' })
    expect(dialog()).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft' })
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus()
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    // Space presses the focused button: the player must not take its release.
    expect(fireEvent.keyUp(document.activeElement!, { key: ' ' })).toBe(true)
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
    expect(dialog()).toBeNull()
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/m1')

    key('Escape')
    fireEvent.click(screen.getByRole('button', { name: 'Close' }))
    await advance(0)
    expect(screen.getByTestId('where')).toHaveTextContent('/title/m1')
  })

  it('Esc closes an open menu and nothing more, also when focus stayed on the player (Safari)', async () => {
    await opened()
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(screen.getByRole('dialog', { name: 'Playback Settings' })).toBeInTheDocument()
    root().focus()
    key('Escape')
    expect(screen.queryByRole('dialog', { name: 'Playback Settings' })).toBeNull()
    expect(screen.queryByRole('alertdialog')).toBeNull()
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/m1')
  })
  it('the card says which episodes are not in the library, then counts down to the next one', async () => {
    answerWith({ next_episode: { ...NEXT, number: 5, skipped: [MISSING] } })
    await opened('/watch/e1?title=One')
    await fire(video(), 'ended')
    const dialog = screen.getByRole('alertdialog', { name: 'Up Next' })
    expect(dialog).toHaveTextContent('S1 E4 is not in your library. Up next: S1 E5.Next Episode10 s')
    fireEvent.pointerEnter(within(dialog).getByRole('button', { name: 'Play Now' }), { pointerType: 'mouse' })
    expect(dialog.querySelector('.pl-ep-card')).toHaveTextContent('Season 1 · Episode 5Two')
  })

  it('the final credits bring the Up Next prompt in place of the skip button', async () => {
    answerWith({ next_episode: NEXT, segments: [{ kind: 'credits', start_ms: 570_000, end_ms: null, final: true }] })
    await opened('/watch/e1?title=One')
    setTime(video(), 580)
    await fire(video(), 'timeupdate')
    expect(screen.getByRole('alertdialog', { name: 'Up Next' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Skip Credits' })).toBeNull()
    fireEvent.click(within(screen.getByRole('alertdialog', { name: 'Up Next' })).getByRole('button', { name: 'Cancel' }))
    // Turned down: the credits play on, and their button runs to the end of the file (`end_ms` null).
    fireEvent.click(screen.getByRole('button', { name: 'Skip Credits' }))
    expect(video().currentTime).toBe(600)
  })

  it('seeks only when the pointer is released on the bar', async () => {
    await opened()
    fake(video()).duration = 600
    await fire(video(), 'loadedmetadata')
    const track = document.querySelector('.pl-track') as HTMLElement
    track.getBoundingClientRect = () => ({ left: 0, width: 200, top: 0, right: 200, bottom: 10, height: 10, x: 0, y: 0, toJSON() {} })
    track.setPointerCapture = vi.fn()
    fireEvent.pointerDown(track, { clientX: 50, pointerId: 1 })
    fireEvent.pointerMove(track, { clientX: 80, pointerId: 1 })
    expect(video().currentTime).toBe(0)
    fireEvent.pointerUp(track, { clientX: 100, pointerId: 1 })
    expect(video().currentTime).toBe(300)
  })

  it('a touch tap on the picture shows or hides the controls; neither a tap nor a mouse click plays or pauses', async () => {
    await opened()
    await advanceUntil(() => !document.querySelector('.pl')!.hasAttribute('data-up'), IDLE_WAIT)
    expect(root()).not.toHaveAttribute('data-up') // playing, the controls have gone
    playMock.mockClear(); pauseMock.mockClear()
    const touchTap = () => { fireEvent.pointerDown(video(), { pointerType: 'touch', pointerId: 2 }); fireEvent.click(video()) }
    touchTap()
    expect(root()).toHaveAttribute('data-up')
    touchTap()
    expect(root()).not.toHaveAttribute('data-up')
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
    // A tap on a control acts on it and leaves the controls up.
    touchTap()
    fireEvent.click(screen.getByRole('button', { name: 'Back 10 seconds' }))
    expect(root()).toHaveAttribute('data-up')
    // A mouse click on the picture does nothing, also after the double-click window.
    fireEvent.pointerDown(video(), { pointerType: 'mouse', pointerId: 1 })
    fireEvent.click(video())
    await advance(DOUBLE_TAP_MS + 10)
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
  })

  it('a pause brings the controls up; while paused a touch tap hides them, and so does the idle time', async () => {
    await opened()
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    playMock.mockClear(); pauseMock.mockClear()
    key('k')
    expect(pauseMock).toHaveBeenCalledTimes(1)
    expect(root()).toHaveAttribute('data-up')
    // The mouse is still: the controls fade after the idle time, though the picture is paused.
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    expect(root()).not.toHaveAttribute('data-up')
    // A touch tap shows them and the next one hides them, as during playback, and neither plays.
    const touchTap = () => { fireEvent.pointerDown(video(), { pointerType: 'touch', pointerId: 2 }); fireEvent.click(video()) }
    touchTap()
    expect(root()).toHaveAttribute('data-up')
    touchTap()
    expect(root()).not.toHaveAttribute('data-up')
    expect(playMock).not.toHaveBeenCalled()
  })

  /** A file with an English and a Spanish text subtitle, moss answering each pick with that track, and a video whose
      stream lists both as text tracks. Returns the two tracks. */
  async function withTwoSubtitles() {
    vi.mocked(loadFiles).mockImplementation(async () => ({ kind: 'episode', files: [{
      id: 'f1', container: 'mkv', duration_ms: 600_000, size: 1, playable: true,
      tracks: [
        { type: 'video', number: 0, codec: 'h264', default: true, forced: false },
        { type: 'audio', number: 1, codec: 'aac', language: 'eng', default: true, forced: false },
        { type: 'subtitle', number: 2, codec: 'subrip', language: 'eng', default: true, forced: false },
        { type: 'subtitle', number: 3, codec: 'subrip', language: 'spa', default: false, forced: false },
      ],
    }] }))
    vi.mocked(requestPlayback).mockImplementation(async (_id, choice) => {
      const pick = choice?.subtitle
      if (pick && 'off' in pick) return { url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 } } as Awaited<ReturnType<typeof requestPlayback>>
      const n = pick && 'track' in pick ? pick.track : 2
      return { url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1, subtitle: n }, subtitle: { format: 'vtt', segments: { playlist_url: `/s${n}.m3u8`, segment_url: `/s${n}-{index}.vtt`, lookback_ms: 30000 } } } as Awaited<ReturnType<typeof requestPlayback>>
    })
    // The page's WebVTT layer never gets its segments; the viewer has no playback preference stored.
    vi.spyOn(globalThis, 'fetch').mockImplementation((input) => String(input instanceof Request ? input.url : input).includes('/me/preferences/')
      ? Promise.resolve(new Response('{"error":{"code":"not_found"}}', { status: 404 }))
      : new Promise(() => {}))
    await opened()
    const eng = { kind: 'subtitles', language: 'eng', mode: 'disabled' as TextTrackMode }
    const spa = { kind: 'subtitles', language: 'spa', mode: 'disabled' as TextTrackMode }
    const tracks = [eng, spa]
    const list = Object.assign(new EventTarget(), { length: 2, 0: eng, 1: spa, [Symbol.iterator]: () => tracks[Symbol.iterator]() })
    Object.defineProperty(video(), 'textTracks', { configurable: true, get: () => list })
    return { eng, spa }
  }
  afterEach(() => { vi.mocked(loadFiles).mockImplementation(async () => ({ kind: 'movie', files: [] })); vi.mocked(requestPlayback).mockReset().mockImplementation(async () => ({ url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 } }) as Awaited<ReturnType<typeof requestPlayback>>) })

  it("Safari's own full-screen player (iPhone): only the picked track shows while in it, all go back on leaving, and the stream is not reloaded", async () => {
    const { eng, spa } = await withTwoSubtitles()
    const loads = vi.mocked(requestPlayback).mock.calls.length
    const streams = vi.mocked(attachPlayback).mock.calls.length
    await fire(video(), 'webkitbeginfullscreen')
    expect([eng.mode, spa.mode]).toEqual(['showing', 'disabled'])
    await fire(video(), 'webkitendfullscreen')
    expect([eng.mode, spa.mode]).toEqual(['disabled', 'disabled'])
    expect(vi.mocked(requestPlayback).mock.calls.length).toBe(loads)
    expect(vi.mocked(attachPlayback).mock.calls.length).toBe(streams)
  })

  it('on an AirPlay screen a new subtitle pick shows the other stream track and does not reload the stream; Off shows none', async () => {
    let wireless = false
    patch('webkitShowPlaybackTargetPicker', { value: vi.fn(), writable: true })
    patch('webkitCurrentPlaybackTargetIsWireless', { get: () => wireless })
    const { eng, spa } = await withTwoSubtitles()
    const streams = vi.mocked(attachPlayback).mock.calls.length
    wireless = true
    await fire(video(), 'webkitcurrentplaybacktargetiswirelesschanged')
    expect([eng.mode, spa.mode]).toEqual(['showing', 'disabled'])
    const loads = vi.mocked(requestPlayback).mock.calls.length
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
    fireEvent.click(screen.getByRole('menuitemradio', { name: /^Spanish/ }))
    await advance(0)
    expect(vi.mocked(requestPlayback).mock.calls.length).toBe(loads + 1)
    expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ track: 3, fileId: 'f1' })
    expect([eng.mode, spa.mode]).toEqual(['disabled', 'showing'])
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
    fireEvent.click(screen.getByRole('menuitemradio', { name: 'Off' }))
    await advance(0)
    expect([eng.mode, spa.mode]).toEqual(['disabled', 'disabled'])
    expect(vi.mocked(attachPlayback).mock.calls.length).toBe(streams)
  })

  it('while it loads, the controls that choose the stream are on and the ones that need it loaded are off', async () => {
    await open()
    const seek = () => screen.getByRole('slider', { name: 'Seek' })
    const off = ['Playback Speed', 'Mute'], on = ['Playback Settings', 'Fullscreen', 'Minimise to a Small Window']
    for (const name of off) expect(screen.getByRole('button', { name })).toBeDisabled()
    for (const name of on) expect(screen.getByRole('button', { name })).toBeEnabled()
    expect(document.querySelector('.pl-vol input')).toBeDisabled()
    expect(seek()).toHaveAttribute('aria-disabled', 'true')
    key('m'); key('ArrowDown'); key('l')
    expect([video().muted, video().volume, video().currentTime]).toEqual([false, 1, 0])
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    for (const name of off) expect(screen.getByRole('button', { name })).toBeEnabled()
    expect(seek()).not.toHaveAttribute('aria-disabled')
  })

  it('a quality picked while it loads is asked for, and the stream still resumes at its position', async () => {
    await open('/watch/m1?t=95000&title=Movie')
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    answerWith({ url: '/stream/b.m3u8', mode: 'transcode' })
    await act(async () => { screen.getByRole('menuitemradio', { name: /720p/ }).click() })
    await advance(0)
    expect(vi.mocked(requestPlayback).mock.lastCall![1]).toMatchObject({ quality: '720p' })
    expect(vi.mocked(attachPlayback).mock.lastCall![1]).toBe('/stream/b.m3u8')
    fake(video()).duration = 600
    await fire(video(), 'loadedmetadata')
    expect(video().currentTime).toBe(95)
  })

  it('combines Quality, Audio and Subtitles in one menu with audio language and codec badge, and shortcuts open the matching tab', async () => {
    const track = (type: string, number: number, language: string, codec = 'aac', title?: string) => ({ type, number, language, codec, title, default: false, forced: false, channels: 2 })
    vi.mocked(loadFiles).mockResolvedValue({
      kind: 'movie',
      files: [{ id: 'f1', playable: true, tracks: [track('audio', 1, 'en', 'aac', 'English 2.0'), track('audio', 2, 'ja', 'opus', 'Japanese 2.0'), track('subtitle', 1, 'en')] }],
    } as never)
    try {
      await opened()
      key('a')
      expect(screen.getByRole('dialog', { name: 'Playback Settings' })).toBeInTheDocument()
      expect(screen.getByRole('tab', { name: 'Audio' })).toHaveAttribute('aria-selected', 'true')
      expect(screen.queryByRole('menuitemradio', { name: /series or account default/i })).toBeNull()
      const jaOption = screen.getByRole('menuitemradio', { name: /Japanese/ })
      expect(jaOption.querySelector('.pm-opt-label')).toHaveTextContent('Japanese')
      expect(jaOption.querySelector('.pm-opt-badge')).toHaveTextContent('Opus 2.0')
      expect(jaOption).not.toHaveTextContent('Japanese 2.0')

      fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
      expect(screen.queryByRole('menuitemradio', { name: /series or account default/i })).toBeNull()
      expect(screen.getByRole('menuitemradio', { name: 'Off' })).toBeInTheDocument()
      expect(screen.getByRole('menuitemradio', { name: /English/ })).toBeInTheDocument()

      key('Escape')
      await advance(0)
      expect(screen.queryByRole('dialog', { name: 'Playback Settings' })).toBeNull()
    } finally {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
    }
  })

  it('two audio tracks in one language: each has its own row, a pick asks moss for that track, and only the track that plays is ticked', async () => {
    const audio = (number: number, codec: string, channels: number, isDefault: boolean) => ({ type: 'audio', number, language: 'en', codec, channels, default: isDefault, forced: false })
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, tracks: [audio(1, 'eac3', 6, true), audio(2, 'ac3', 2, false)] }] } as never)
    vi.mocked(requestPlayback).mockImplementation(async (_id, choice) => {
      const pick = choice?.audio
      return { url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: pick && 'track' in pick ? pick.track : 1 }, next_episode: null, next_missing: null } as never
    })
    const ticks = () => screen.getAllByRole('menuitemradio').map((o) => [o.querySelector('.pm-opt-badge')!.textContent, o.getAttribute('aria-checked')])
    try {
      await opened()
      key('a')
      expect(ticks()).toEqual([['E-AC-3 5.1', 'true'], ['AC-3 2.0', 'false']])
      fireEvent.click(screen.getAllByRole('menuitemradio')[1]!)
      await advance(0)
      expect(vi.mocked(requestPlayback).mock.lastCall?.[1]?.audio).toEqual({ track: 2, fileId: 'f1' })
      key('a')
      expect(ticks()).toEqual([['E-AC-3 5.1', 'false'], ['AC-3 2.0', 'true']])
    } finally {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
      answerWith({})
    }
  })

  // The picks of the verify-kownip journey player-controls (pc-remux-track, then pc-menu.Audio.pick-1 to pick-3).
  it('picks one after another: each asks moss for its track of the file, only that row is ticked, and the track that plays asks nothing', async () => {
    const audio = (number: number, language: string, codec: string, channels: number, isDefault: boolean) => ({ type: 'audio', number, language, codec, channels, default: isDefault, forced: false })
    const tracks = [audio(1, 'en', 'eac3', 6, true), audio(2, 'en', 'ac3', 2, false), audio(3, 'fr', 'aac', 2, false)]
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, tracks }] } as never)
    // As moss does: a track pick plays that track, a language plays the first track in it, and no pick plays the default.
    vi.mocked(requestPlayback).mockImplementation(async (_id, choice) => {
      const pick = choice?.audio as { track: number } | { language: string } | string | undefined
      const lang = typeof pick === 'string' ? pick : pick && 'language' in pick ? pick.language : undefined
      const played = pick && typeof pick === 'object' && 'track' in pick ? pick.track : (tracks.find((t) => t.language === lang)?.number ?? 1)
      return { url: `/stream/a${played}.m3u8`, mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: played }, next_episode: null, next_missing: null } as never
    })
    const ticks = () => screen.getAllByRole('menuitemradio').map((o) => o.getAttribute('aria-checked'))
    const pick = async (row: number) => {
      key('a')
      fireEvent.click(screen.getAllByRole('menuitemradio')[row]!)
      await advance(0)
    }
    try {
      await opened()
      for (const [row, number] of [[2, 3], [0, 1], [1, 2]] as const) {
        const asked = vi.mocked(requestPlayback).mock.calls.length
        await pick(row)
        expect(vi.mocked(requestPlayback).mock.calls.length, `a pick of track ${number} asks once`).toBe(asked + 1)
        expect(vi.mocked(requestPlayback).mock.lastCall?.[1]).toMatchObject({ audio: { track: number, fileId: 'f1' }, fileId: 'f1' })
        key('a')
        expect(ticks()).toEqual(['false', 'false', 'false'].map((v, i) => (i === row ? 'true' : v)))
        key('Escape')
        await advance(0)
      }
      const asked = vi.mocked(requestPlayback).mock.calls.length
      await pick(1)
      expect(vi.mocked(requestPlayback).mock.calls.length).toBe(asked)
    } finally {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
      answerWith({})
    }
  })

  describe('the file that plays', () => {
    const track = (type: string, number: number, language: string, codec = 'aac') => ({ type, number, language, codec, default: false, forced: false, channels: 2 })
    // kow's first playable file (an edition) is not the file moss picks (the one without an edition).
    const edition = { id: 'f1', edition: "Director's Cut", playable: true, tracks: [track('audio', 1, 'en'), track('subtitle', 2, 'fr', 'webvtt')] }
    const plain = { id: 'f2', playable: true, tracks: [track('audio', 1, 'de'), track('audio', 2, 'ja'), track('subtitle', 3, 'es', 'webvtt')] }
    const lastAsked = () => vi.mocked(requestPlayback).mock.lastCall?.[1]
    beforeEach(() => { vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [edition, plain] } as never) })
    afterEach(() => {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
      vi.mocked(loadSubtitle).mockResolvedValue(null)
      vi.mocked(loadItemAudio).mockResolvedValue(null)
    })

    it('the Audio and Subtitles tabs list the tracks of the file moss plays, and a subtitle pick names that file', async () => {
      answerWith({ file_id: 'f2' })
      await opened()
      expect(lastAsked()?.fileId).toBeUndefined() // moss picks the file
      key('a')
      expect(screen.getAllByRole('menuitemradio').map((o) => o.querySelector('.pm-opt-label')!.textContent)).toEqual(['German', 'Japanese'])
      fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
      expect(screen.queryByRole('menuitemradio', { name: /French/ })).toBeNull()
      fireEvent.click(screen.getByRole('menuitemradio', { name: /Spanish/ }))
      await advance(0)
      expect(lastAsked()).toMatchObject({ fileId: 'f2', subtitle: { track: 3, fileId: 'f2' } })
    })

    it('a saved subtitle track of a file that is not the first is asked with its file', async () => {
      vi.mocked(loadSubtitle).mockResolvedValue({ pick: { track: 3 }, fileId: 'f2' })
      answerWith({ file_id: 'f2', tracks: { audio: 1, subtitle: 3 } })
      await open()
      await advance(50)
      expect(vi.mocked(requestPlayback).mock.calls.map(([, c]) => c)).toEqual([{ quality: 'auto', fileId: 'f2', subtitle: { track: 3, fileId: 'f2' }, audio: undefined }])
    })

    it('the file and the audio track in the address are asked for', async () => {
      answerWith({ file_id: 'f1' })
      await open('/watch/m1?title=Movie&file=f1&audio=track:1&subtitle=track:2')
      await advance(50)
      expect(lastAsked()).toMatchObject({ fileId: 'f1', audio: { track: 1, fileId: 'f1' }, subtitle: { track: 2, fileId: 'f1' } })
    })

    it('a Play with a file and an audio track opens the player on that file', async () => {
      function Page() {
        const play = useRawPlay()
        return <button type="button" onClick={() => play({ id: 'm1', title: 'Movie', fileId: 'f1', audio: { track: 1, fileId: 'f1' } })}>Play</button>
      }
      answerWith({ file_id: 'f1' })
      render(
        <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
          <MemoryRouter initialEntries={['/title/m1']}><PlayerProvider><Where /><Page /></PlayerProvider></MemoryRouter>
        </QueryClientProvider>,
      )
      await advance(0)
      fireEvent.click(screen.getByRole('button', { name: 'Play' }))
      await advance(50)
      expect(screen.getByTestId('where').textContent).toBe('/watch/m1')
      expect(lastAsked()).toMatchObject({ fileId: 'f1', audio: { track: 1, fileId: 'f1' } })
    })
  })

  it('Other settings turns the debug info on and off, keeps the choice on this device, and describes the file moss chose', async () => {
    const file = (id: string, codec: string) => ({ id, container: 'matroska', playable: true, size: 2_000_000_000, duration_ms: 4_000_000, tracks: [{ type: 'video', number: 1, codec, width: 1920, height: 1080, default: true, forced: false }] })
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [file('f1', 'h264'), file('f2', 'av1')] } as never)
    answerWith({ file_id: 'f2', protocol: 'hls', packager: 'fmp4', processing: { video: 'remux' } })
    try {
      await opened()
      expect(screen.queryByRole('region', { name: 'Debug Info' })).toBeNull()
      key('v')
      fireEvent.click(screen.getByRole('tab', { name: 'Other Settings' }))
      fireEvent.click(screen.getByRole('switch', { name: 'Debug Info' }))
      const panel = screen.getByRole('region', { name: 'Debug Info' })
      expect(within(panel).getByRole('region', { name: 'Source File' })).toHaveTextContent('4.0 Mbps')
      expect(within(panel).getByRole('region', { name: 'Source File' })).toHaveTextContent('AV1')
      expect(within(panel).getByRole('region', { name: 'Stream' })).toHaveTextContent('AV1 · Direct Stream')
      expect(localStorage.getItem('kow.player.debugInfo')).toBe('true')

      fireEvent.click(within(panel).getByRole('button', { name: 'Close Debug Info' }))
      expect(screen.queryByRole('region', { name: 'Debug Info' })).toBeNull()
      expect(localStorage.getItem('kow.player.debugInfo')).toBe('false')
      expect(document.activeElement).toBe(document.querySelector('.pl'))
    } finally {
      localStorage.removeItem('kow.player.debugInfo')
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
      answerWith({})
    }
  })

  it('shows a toast when A is pressed on a file with no audio tracks', async () => {
    await opened()
    key('a')
    expect(screen.getByText('No audio tracks for this title')).toBeInTheDocument()
  })

  it('opens the Audio tab for a single track, so its codec shows, and the Subtitles tab when there are none', async () => {
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{
      id: 'f1', container: 'mkv', duration_ms: 600_000, size: 1, playable: true,
      tracks: [
        { type: 'video', number: 0, codec: 'h264', default: true, forced: false },
        { type: 'audio', number: 1, codec: 'eac3', channels: 6, language: 'eng', default: true, forced: false },
      ],
    }] } as never)
    try {
      await opened()
      key('a')
      const dialog = screen.getByRole('dialog', { name: 'Playback Settings' })
      expect(within(dialog).getByRole('tab', { name: 'Audio' })).toHaveAttribute('aria-selected', 'true')
      const only = within(dialog).getByRole('menuitemradio', { name: /English/ })
      expect(only).toHaveAttribute('aria-checked', 'true')
      expect(only.querySelector('.pm-opt-badge')).not.toBeEmptyDOMElement()
      fireEvent.click(within(dialog).getByRole('tab', { name: 'Subtitles' }))
      expect(within(dialog).getByRole('menuitemradio', { name: 'Off' })).toHaveAttribute('aria-checked', 'true')
      expect(within(dialog).getByText('No subtitles for this title')).toBeInTheDocument()
    } finally {
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
    }
  })

  it('names what plays to the system (the AirPlay screen shows it), and takes the name back when it closes', async () => {
    document.title = 'kownip'
    const session: { metadata: unknown } = { metadata: null }
    Object.defineProperty(navigator, 'mediaSession', { configurable: true, value: session })
    vi.stubGlobal('MediaMetadata', class { constructor(init: object) { Object.assign(this, init) } })
    try {
      vi.mocked(loadFiles).mockResolvedValue({ kind: 'episode', files: [] } as never)
      vi.mocked(loadEpisode).mockResolvedValueOnce({ id: 'e1', series_id: 's1', season_id: 'z1', season_number: 1, number: 1, title: 'Pilot', files: [], thumb_url: '/images/episodes/e1/thumb', still_url: '/images/series/s1/episodes/1/1/still' } as never)
      await open('/watch/e1?title=Pilot&sub=Show%20%C2%B7%20S1%20E1')
      expect(session.metadata).toMatchObject({ title: 'Pilot', artist: 'Show · S1 E1' })
      expect(document.title).toBe('Pilot · Show · S1 E1')
      // The AirPlay picker and the lock screen show the episode's still, not the site's icon.
      await advance(0)
      expect((session.metadata as { artwork: { src: string }[] }).artwork.map((a) => a.src.replace(/[?&]w=\d+$/, ''))).toEqual([
        expect.stringMatching(/\/images\/series\/s1\/episodes\/1\/1\/still$/), expect.stringMatching(/\/images\/series\/s1\/backdrop$/), expect.stringMatching(/\/images\/series\/s1\/poster$/),
      ])
      cleanup()
      expect(session.metadata).toBeNull()
      expect(document.title).toBe('kownip')
    } finally {
      delete (navigator as unknown as { mediaSession?: unknown }).mediaSession
      vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
    }
  })

  describe('the cast button', () => {
    const remote = { watchAvailability: vi.fn(), cancelWatchAvailability: vi.fn(() => Promise.resolve()), prompt: vi.fn(() => Promise.resolve()) }
    const screens = (found: boolean) => remote.watchAvailability.mockImplementation((cb: (a: boolean) => void) => { cb(found); return Promise.resolve(1) })
    beforeEach(() => { screens(true); Object.defineProperty(HTMLMediaElement.prototype, 'remote', { configurable: true, get: () => remote }) })
    afterEach(() => { delete (HTMLMediaElement.prototype as unknown as { remote?: unknown }).remote })

    it('at phone width is in the top row, not in the bottom row', async () => {
      await open() // every media query matches here: a phone
      expect(screen.getByRole('button', { name: 'Cast' })).toBeDisabled() // nothing to cast yet
      cleanup()
      await opened()
      expect(within(root().querySelector<HTMLElement>('.pl-head')!).getByRole('button', { name: 'Cast' })).toBeInTheDocument()
      expect(within(root().querySelector<HTMLElement>('.pl-foot')!).queryByRole('button', { name: /^Cast/ })).toBeNull()
    })

    it('opens the Watch Party panel of a room with suggestions, and adding one says so', async () => {
      const watchParty = makeWatchParty({
        room: makeRoom({ item_id: 'm1', suggested: [{ item_id: 's1', reason: 'next_episode' }] }),
        memberId: 'u1:d1',
        members: [makeMember()],
      })
      watchParty.send = vi.fn()
      await opened('/watch/m1?title=Movie', watchParty)
      fireEvent.click(within(root().querySelector<HTMLElement>('.pl-head')!).getByRole('button', { name: /^Watch Party/ }))
      await advance(400)
      fireEvent.click(screen.getByRole('button', { name: /^Add .* to the queue$/ }))
      expect(watchParty.send).toHaveBeenCalledWith({ t: 'queue_add', item_id: 's1', at: 'end' })
      expect(screen.getByText('Added to the queue')).toBeInTheDocument()
    })

    it('on desktop stays in the top row to the right of the Watch Party pill', async () => {
      vi.stubGlobal('matchMedia', vi.fn(() => ({ matches: false, media: '', addEventListener: vi.fn(), removeEventListener: vi.fn() })))
      try {
        const watchParty = makeWatchParty({
          room: makeRoom({ item_id: 'm1' }),
          memberId: 'u1:d1',
          members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })],
        })
        await opened('/watch/m1?title=Movie', watchParty)
        const head = root().querySelector<HTMLElement>('.pl-head')!
        const watchPartyBtn = within(head).getByRole('button', { name: /^Watch Party/ })
        const castBtn = within(head).getByRole('button', { name: 'Cast' })
        expect(watchPartyBtn.compareDocumentPosition(castBtn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
        expect(within(root().querySelector<HTMLElement>('.pl-foot')!).queryByRole('button', { name: /^Cast|Watch Party/ })).toBeNull()
      } finally { vi.unstubAllGlobals() }
    })
  })

  it('a click on the picture while it loads brings the buttons back without pausing; Pause then pauses', async () => {
    await opened()
    await fire(video(), 'waiting')
    expect(root()).toHaveAttribute('data-hush')
    playMock.mockClear(); pauseMock.mockClear()
    fireEvent.click(video())
    expect(root()).not.toHaveAttribute('data-hush')
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(pauseMock).toHaveBeenCalledTimes(1)
  })

  it('desktop double-click on right or left seeks by 10s every two clicks, supports slower 300ms double-clicks, and a single click never pauses', async () => {
    await opened()
    mockVideoRect()
    setTime(video(), 100)
    playMock.mockClear(); pauseMock.mockClear()
    tapVideo('mouse', 800)
    await advance(300)
    tapVideo('mouse', 800)
    expect(video().currentTime).toBe(110)
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
    await advance(50)
    tapVideo('mouse', 800)
    expect(video().currentTime).toBe(110)
    await advance(50)
    tapVideo('mouse', 800)
    expect(video().currentTime).toBe(120)
    expect(pauseMock).not.toHaveBeenCalled()
    await advance(TALLY_MS + 10)
    tapVideo('mouse', 200)
    await advance(50)
    tapVideo('mouse', 200)
    expect(video().currentTime).toBe(110)
    expect(pauseMock).not.toHaveBeenCalled()
    await advance(TALLY_MS + 10)
    tapVideo('mouse', 800)
    await advance(DOUBLE_TAP_MS + 10)
    tapVideo('mouse', 500) // the centre strip
    await advance(DOUBLE_TAP_MS + 10)
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
  })

  it('mobile double-tap with controls hidden seeks every two taps, keeps controls hidden, shows side tally, and single tap toggles controls after DOUBLE_TAP_MS', async () => {
    await opened()
    mockVideoRect()
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    expect(root()).not.toHaveAttribute('data-up')
    setTime(video(), 100)
    playMock.mockClear(); pauseMock.mockClear()
    tapVideo('touch', 800)
    await advance(50)
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(110)
    expect(root()).not.toHaveAttribute('data-up')
    expect(document.querySelector('.pl-side-hop')).toHaveTextContent('+10s')
    expect(document.querySelector('.pl-side-hop')).toHaveAttribute('data-dir', '1')
    await advance(50)
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(110)
    await advance(50)
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(120)
    expect(document.querySelector('.pl-side-hop')).toHaveTextContent('+20s')
    await advance(TALLY_MS + 300)
    tapVideo('touch', 200)
    await advance(50)
    tapVideo('touch', 200)
    expect(video().currentTime).toBe(110)
    expect(document.querySelector('.pl-side-hop')).toHaveTextContent('−10s')
    expect(document.querySelector('.pl-side-hop')).toHaveAttribute('data-dir', '-1')
    await advance(TALLY_MS + 300)
    tapVideo('touch', 800)
    await advance(TAP_ACT_MS - 50)
    expect(root()).not.toHaveAttribute('data-up')
    await advance(60)
    expect(root()).toHaveAttribute('data-up')
    await advance(DOUBLE_TAP_MS)
    tapVideo('touch', 800)
    await advance(TAP_ACT_MS + 10)
    expect(root()).not.toHaveAttribute('data-up')
    expect(pauseMock).not.toHaveBeenCalled()
    expect(playMock).not.toHaveBeenCalled()
  })

  it('a second tap after the controls came up still seeks within DOUBLE_TAP_MS, and puts the controls back as they were', async () => {
    await opened()
    mockVideoRect()
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    setTime(video(), 100)
    // Controls hidden: the first tap shows them at TAP_ACT_MS; the second tap seeks and hides them again.
    tapVideo('touch', 800)
    await advance(TAP_ACT_MS + 50)
    expect(root()).toHaveAttribute('data-up')
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(110)
    expect(root()).not.toHaveAttribute('data-up')
    expect(document.querySelector('.pl-side-hop')).toHaveTextContent('+10s')
    // After DOUBLE_TAP_MS the window is closed: the next tap is a new single tap, not a seek.
    await advance(TALLY_MS + 300)
    tapVideo('touch', 800)
    await advance(DOUBLE_TAP_MS + 10)
    expect(root()).toHaveAttribute('data-up')
    expect(video().currentTime).toBe(110)
    // Controls up: the first tap hides them at TAP_ACT_MS; the second tap seeks and shows them again.
    tapVideo('touch', 200)
    await advance(TAP_ACT_MS + 50)
    expect(root()).not.toHaveAttribute('data-up')
    tapVideo('touch', 200)
    expect(video().currentTime).toBe(100)
    expect(root()).toHaveAttribute('data-up')
  })

  it('double-tap when controls are up seeks and keeps controls up without a duplicate side tally', async () => {
    await opened()
    mockVideoRect()
    await advanceUntil(() => !root().hasAttribute('data-up'), IDLE_WAIT)
    setTime(video(), 100)
    tapVideo('touch', 500)
    await advance(DOUBLE_TAP_MS + 10)
    expect(root()).toHaveAttribute('data-up')
    tapVideo('touch', 800)
    await advance(50)
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(110)
    expect(root()).toHaveAttribute('data-up')
    expect(document.querySelector('.pl-side-hop')).toBeNull()
    expect(document.querySelector('.pl-tally')).toHaveTextContent('+10s')
  })

  it('tapping left then right once each does not seek', async () => {
    await opened()
    mockVideoRect()
    setTime(video(), 100)
    tapVideo('touch', 200)
    await advance(50)
    tapVideo('touch', 800)
    await advance(DOUBLE_TAP_MS + 10)
    expect(video().currentTime).toBe(100)
  })

  it('uses playback preference seek_seconds for buttons, J/L and arrow shortcuts, key list, and double-tap', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/v1/me/preferences/playback') {
        return new Response(JSON.stringify({ value: { version: 1, seek_seconds: 30 }, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
      }
      return new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 })
    }))
    await opened()
    await advance(0)
    mockVideoRect()
    setTime(video(), 100)
    const forward = screen.getByRole('button', { name: 'Forward 30 seconds' })
    expect(screen.getByRole('button', { name: 'Back 30 seconds' })).toBeInTheDocument()

    fireEvent.click(forward)
    expect(video().currentTime).toBe(130)

    key('j')
    expect(video().currentTime).toBe(100)
    key('l')
    expect(video().currentTime).toBe(130)
    key('ArrowLeft')
    expect(video().currentTime).toBe(100)
    key('ArrowRight')
    expect(video().currentTime).toBe(130)

    await advance(TALLY_MS + 300)
    tapVideo('touch', 800)
    await advance(50)
    tapVideo('touch', 800)
    expect(video().currentTime).toBe(160)
    expect(document.querySelector('.pl-tally')).toHaveTextContent('+30s')

    await advance(TALLY_MS + 300)
    tapVideo('touch', 200)
    await advance(50)
    tapVideo('touch', 200)
    expect(video().currentTime).toBe(130)
    expect(document.querySelector('.pl-tally')).toHaveTextContent('−30s')

    key('?')
    expect(screen.getAllByText('Back or forward 30 seconds')).toHaveLength(2)
  })
})

describe('the playback preference', () => {
  const prefs = (value: object) => vi.stubGlobal('fetch', vi.fn(async (url: string) => url === '/api/v1/me/preferences/playback'
    ? new Response(JSON.stringify({ value: { version: 1, ...value }, updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
    : new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 })))
  afterEach(() => localStorage.clear())

  it('the first stream asks for the preferred quality', async () => {
    prefs({ quality: '720p' })
    answerWith({ mode: 'transcode', transcode_reason: 'quality' })
    await opened()
    expect(vi.mocked(requestPlayback).mock.calls.map(([, c]) => c?.quality)).toEqual(['720p'])
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(screen.getByRole('menuitemradio', { name: '720p' })).toHaveAttribute('aria-checked', 'true')
  })

  it('a preferred quality the server cannot transcode to shows Original', async () => {
    prefs({ quality: '720p' })
    await opened()
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(screen.getByRole('menuitemradio', { name: 'Original' })).toHaveAttribute('aria-checked', 'true')
  })

  describe('a 4K file', () => {
    const video4k = { type: 'video', number: 1, codec: 'h264', width: 3840, height: 1600, default: true, forced: false }
    const audio = (codec: string) => ({ type: 'audio', number: 1, language: 'en', codec, default: true, forced: false })
    const pgs = { type: 'subtitle', number: 1, language: 'en', codec: 'hdmv_pgs_subtitle', default: false, forced: false }
    const withFile = (audioCodec: string) => vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, tracks: [video4k, audio(audioCodec), pgs] }] } as never)
    const options = () => screen.getAllByRole('menuitemradio').map((o) => [o.querySelector('.pm-opt-label')!.textContent, o.querySelector('.pm-opt-badge')?.textContent ?? null, o.getAttribute('aria-checked')])
    afterEach(() => vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never))

    it('names the file as 4K, tagged Original, above the presets', async () => {
      prefs({})
      withFile('aac')
      await opened()
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      expect(options()).toEqual([['Automatic', null, 'true'], ['4K', 'Original', 'false'], ['1080p', null, 'false'], ['720p', null, 'false'], ['480p', null, 'false']])
    })

    it('keeps 4K Original when only the audio is converted', async () => {
      prefs({})
      withFile('truehd')
      answerWith({ mode: 'transcode', transcode_reason: 'codec_unsupported', processing: { video: 'remux', audio: 'transcode' } })
      await opened()
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      expect(options()[1]).toEqual(['4K', 'Original', 'false'])
    })

    it('drops the Original tag when moss converts the video at its own height', async () => {
      prefs({})
      withFile('aac')
      answerWith({ mode: 'transcode', transcode_reason: 'codec_unsupported', processing: { video: 'transcode', audio: 'remux' } })
      await opened()
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      expect(options()[1]).toEqual(['4K', null, 'false'])
    })

    it('says that a conversion is lower because the server would not keep up', async () => {
      prefs({})
      withFile('aac')
      answerWith({ mode: 'transcode', transcode_reason: 'hdr', lowered_for_speed: true, processing: { video: 'transcode', audio: 'remux' } })
      await opened()
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      expect(options()[0]).toEqual(['Automatic', null, 'true'])
      expect(screen.getByText(/lower resolution so the server keeps up/)).toBeInTheDocument()
    })

    it('tags a subtitle with its format, not brackets', async () => {
      prefs({})
      withFile('aac')
      await opened()
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
      expect(options()[1]).toEqual(['English · burned in', 'PGS', 'false'])
    })
  })

  describe('a PGS track', () => {
    const pgsTrack = { type: 'subtitle', number: 3, language: 'en', codec: 'hdmv_pgs_subtitle', default: false, forced: false }
    const withFile = (container: string) => vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, container, tracks: [pgsTrack] }] } as never)
    const segments = { playlist_url: '/video/tok/m/index-t3.m3u8', segment_url: '/video/tok/m/seg-{index}-t3.sup', lookback_ms: 30000 }
    const playable = () => Object.defineProperty(video(), 'readyState', { value: 4, configurable: true })
    const stubFetch = () => vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => url.endsWith('.sup')
      ? new Response(new Uint8Array(), { status: 200 })
      : url.endsWith('index-t3.m3u8') ? new Response('#EXTM3U\n#EXTINF:10,\nseg-0-t3.sup\n', { status: 200 })
      : init?.method === 'PUT'
        ? new Response(JSON.stringify({ value: JSON.parse(String(init.body)), updated_at: '2026-01-01T00:00:00Z' }), { status: 200 })
        : new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 })))
    const pickEnglish = async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
      fireEvent.click(screen.getByRole('menuitemradio', { name: /English/ }))
      await advance(0)
    }
    // The layer is a lazy chunk: load it on the real clock first, or the fake clock runs out before the import ends.
    beforeAll(async () => { await import('./subtitles/PgsLayer') })
    beforeEach(() => { pgs.made = []; pgs.fail = false; stubFetch() })
    afterEach(() => vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never))

    it('from Matroska is asked as a track and drawn over the video, not burned in', async () => {
      withFile('matroska')
      await opened()
      answerWith({ tracks: { audio: 1, subtitle: 3 }, subtitle: { number: 3, format: 'pgs', codec: 'hdmv_pgs_subtitle', segments } })
      expect(screen.queryByText(/burned in/)).toBeNull()
      playable()
      await pickEnglish()
      await advanceUntil(() => pgs.made.length > 0 && !!pgs.made[0]!.buffer, 1000)
      expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ track: 3, fileId: 'f1' })
      const canvas = pgs.made[0]!.canvas
      expect(canvas).toHaveClass('pl-pgs')
      expect(canvas.previousElementSibling).toBe(video()) // under the controls
    })

    it('that libpgs cannot read is burned in instead, with a note', async () => {
      withFile('matroska')
      pgs.fail = true
      await opened()
      answerWith({ tracks: { audio: 1, subtitle: 3 }, subtitle: { number: 3, format: 'pgs', codec: 'hdmv_pgs_subtitle', segments } })
      playable()
      await pickEnglish()
      await advanceUntil(() => vi.mocked(requestPlayback).mock.calls.length >= 3, 1000)
      expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ burn: 3, fileId: 'f1' })
      expect(document.querySelector(".pl-toast")?.textContent).toBe("Couldn't show the subtitles. They are burned into the video instead")
    })

    it('that libpgs cannot read in a 4K video is converted only when the person asks for it', async () => {
      vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, container: 'matroska', tracks: [{ type: 'video', number: 1, codec: 'h264', width: 3840, height: 2160, default: true, forced: false }, pgsTrack] }] } as never)
      pgs.fail = true
      await opened()
      answerWith({ tracks: { audio: 1, subtitle: 3 }, subtitle: { number: 3, format: 'pgs', codec: 'hdmv_pgs_subtitle', segments } })
      playable()
      await pickEnglish()
      await advanceUntil(() => !!screen.queryByRole('button', { name: 'Convert the Video' }), 1000)
      expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ track: 3, fileId: 'f1' })
      answerWith({ tracks: { audio: 1 }, subtitle: null })
      fireEvent.click(screen.getByRole('button', { name: 'Convert the Video' }))
      await advance(0)
      expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ burn: 3, fileId: 'f1' })
      expect(screen.queryByRole('button', { name: 'Convert the Video' })).toBeNull()
    })

    it('from MP4 has no raw document, so it is burned in', async () => {
      withFile('mov,mp4,m4a,3gp,3g2,mj2')
      await opened()
      await pickEnglish()
      expect(vi.mocked(requestPlayback).mock.calls.at(-1)?.[1]?.subtitle).toEqual({ burn: 3, fileId: 'f1' })
    })
  })

  it('a saved cap at or above the file height plays the file as it is', async () => {
    prefs({ quality: '1080p' })
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'movie', files: [{ id: 'f1', playable: true, tracks: [{ type: 'video', number: 1, codec: 'h264', width: 1920, height: 800, default: true, forced: false }] }] } as never)
    await opened()
    expect(vi.mocked(requestPlayback).mock.calls.map(([, c]) => c?.quality)).toEqual(['auto'])
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(screen.getAllByRole('menuitemradio').map((o) => o.querySelector('.pm-opt-label')!.textContent)).toEqual(['Automatic', '1080p', '720p', '480p'])
    vi.mocked(loadFiles).mockResolvedValue({ files: [] } as never)
  })

  it('Hide controls after Never keeps the controls up while the picture plays', async () => {
    prefs({ hide_controls_seconds: 0 })
    await opened()
    await advance(IDLE_WAIT * 3)
    expect(root()).toHaveAttribute('data-up')
  })

  it('Hide Controls After 5 s keeps them up for 5 seconds', async () => {
    prefs({ hide_controls_seconds: 5 })
    await opened()
    fireEvent.pointerMove(root(), { pointerType: 'mouse' })
    await advance(4900)
    expect(root()).toHaveAttribute('data-up')
    await advance(200)
    expect(root()).not.toHaveAttribute('data-up')
  })

  it('with Skip intro button off, an intro offers no skip button', async () => {
    prefs({ skip_buttons: false })
    answerWith({ segments: [{ kind: 'intro', start_ms: 0, end_ms: 60_000, final: false }] })
    await opened()
    setTime(video(), 10)
    await fire(video(), 'timeupdate')
    expect(screen.queryByRole('button', { name: 'Skip Intro' })).toBeNull()
  })

  it('with Play next episode off, the next episode is offered and waits for the viewer', async () => {
    prefs({ autoplay_next_episode: false })
    answerWith({ next_episode: NEXT })
    await opened('/watch/e1?title=One')
    await fire(video(), 'ended')
    const dialog = screen.getByRole('alertdialog', { name: 'Up Next' })
    expect(dialog).not.toHaveTextContent('10 s')
    await advance(15_000)
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/e1')
    fireEvent.click(within(dialog).getByRole('button', { name: 'Play Now' }))
    await advance(0)
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/e2')
  })

  it('Remember volume starts at the volume last used here, and keeps the one the viewer sets', async () => {
    localStorage.setItem('kow.player.volume', '0.4')
    prefs({})
    await opened()
    expect(video().volume).toBe(0.4)
    fireEvent.change(screen.getByRole('slider', { name: 'Volume' }), { target: { value: '0.7' } })
    expect(localStorage.getItem('kow.player.volume')).toBe('0.7')
  })

  it('with Remember volume off, the stream starts at full volume and nothing is kept', async () => {
    localStorage.setItem('kow.player.volume', '0.4')
    prefs({ remember_volume: false })
    await opened()
    expect(video().volume).toBe(1)
    fireEvent.change(screen.getByRole('slider', { name: 'Volume' }), { target: { value: '0.7' } })
    expect(localStorage.getItem('kow.player.volume')).toBe('0.4')
  })
})

describe('a file that moss is still preparing', () => {
  const preparing = () => new ApiError(503, 'preparing', 'Preparing', undefined, 5)
  const ok = { url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 } } as Awaited<ReturnType<typeof requestPlayback>>
  const run = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
  afterEach(() => { vi.mocked(requestPlayback).mockReset().mockImplementation(async () => ok) })

  it('shows that it prepares, sends the same request after Retry-After, then plays', async () => {
    vi.mocked(requestPlayback).mockRejectedValueOnce(preparing()).mockResolvedValueOnce(ok)
    await open()
    expect(screen.getByText('Getting ready to play this file…')).toBeInTheDocument()
    expect(requestPlayback).toHaveBeenCalledTimes(1)
    await run(5000)
    expect(requestPlayback).toHaveBeenCalledTimes(2)
    expect(vi.mocked(requestPlayback).mock.calls[1]).toEqual(vi.mocked(requestPlayback).mock.calls[0])
    expect(attachPlayback).toHaveBeenCalledWith(video(), '/stream/a.m3u8', 0, expect.any(Function))
    expect(screen.queryByText('Getting ready to play this file…')).toBeNull()
  })

  it('sends no more requests after the player closes', async () => {
    vi.mocked(requestPlayback).mockRejectedValue(preparing())
    await open()
    expect(requestPlayback).toHaveBeenCalledTimes(1)
    cleanup()
    await run(60_000)
    expect(requestPlayback).toHaveBeenCalledTimes(1)
  })

  it('fails after 5 minutes of preparing', async () => {
    vi.mocked(requestPlayback).mockRejectedValue(preparing())
    await open()
    for (let i = 0; i < 60; i++) await run(5000)
    expect(screen.getByText('This file is taking too long to prepare. Try again later.')).toBeInTheDocument()
    const calls = vi.mocked(requestPlayback).mock.calls.length
    await run(60_000)
    expect(requestPlayback).toHaveBeenCalledTimes(calls)
  })
})

describe('a file whose source is not available', () => {
  const unavailable = (reason: string, message = 'The source is gone') => new ApiError(503, 'source_unavailable', message, { reason })
  const ok = { url: '/stream/a.m3u8', mode: 'remux', file_id: 'f1', segments: NO_SEGMENTS, tracks: { audio: 1 } } as Awaited<ReturnType<typeof requestPlayback>>
  // The messages name a film: every test starts on a movie, whichever test ran before it.
  beforeEach(() => { vi.mocked(loadFiles).mockImplementation(async () => ({ kind: 'movie', files: [] })) })
  afterEach(() => {
    vi.mocked(requestPlayback).mockReset().mockImplementation(async () => ok)
    vi.mocked(loadFiles).mockReset().mockImplementation(async () => ({ kind: 'movie', files: [] }))
  })

  it('names no download client or engine on a server without acquisition', async () => {
    vi.mocked(requestPlayback).mockRejectedValue(unavailable('provider_removed'))
    await open(undefined, null, null, [], false)
    expect(screen.getByText('This movie streams on demand, which is turned off on this server.')).toBeInTheDocument()
  })
  it("shows moss's message for a reason it does not know", async () => {
    vi.mocked(requestPlayback).mockRejectedValue(unavailable('disk_on_fire', 'The source disk is on fire.'))
    await open()
    expect(screen.getByText('The source disk is on fire.')).toBeInTheDocument()
  })
})

describe('where an address starts', () => {
  const startOf = async (path: string) => {
    answerWith({ resume_position_ms: 240_000 })
    await open(path)
    fake(video()).duration = 600
    await fire(video(), 'loadedmetadata')
    return video().currentTime
  }
  afterEach(() => window.history.replaceState(null, '', '/'))

  it('with no position in it (a link), at the saved place', async () => {
    expect(await startOf('/watch/m1')).toBe(240)
  })

  it.each([['with no place', undefined, '', 240], ['from the beginning', 0, '0', 0], ['at a place', 95_000, '95000', 95]])('a Play %s starts there, and its address says so', async (_what, startMs, t, at) => {
    answerWith({ resume_position_ms: 240_000 })
    function Card() {
      const play = useRawPlay()
      const { search } = useLocation()
      return <><button type="button" onClick={() => play({ id: 'm1', title: 'Movie', startMs })}>Play</button><output data-testid="t">{new URLSearchParams(search).get('t')}</output></>
    }
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><MemoryRouter><PlayerProvider><Card /></PlayerProvider></MemoryRouter></QueryClientProvider>)
    fireEvent.click(screen.getByRole('button', { name: 'Play' }))
    await advance(0)
    expect(screen.getByTestId('t')).toHaveTextContent(new RegExp(`^${t}$`))
    fake(video()).duration = 600
    await fire(video(), 'loadedmetadata')
    expect(video().currentTime).toBe(at)
  })

  it('from the beginning when it asks for that', async () => {
    expect(await startOf('/watch/m1?t=0&title=Movie')).toBe(0)
  })

  it('keeps the place of the stream, for a reload', async () => {
    window.history.replaceState({ idx: 3 }, '', '#/watch/m1?t=0&title=Movie')
    await open('/watch/m1?t=0&title=Movie')
    setTime(video(), 75)
    await fire(video(), 'pause')
    expect(window.location.hash).toBe('#/watch/m1?t=75000&title=Movie')
    expect(window.history.state).toEqual({ idx: 3 })
    setTime(video(), 600) // the end: a reload starts again
    await fire(video(), 'pause')
    expect(window.location.hash).toBe('#/watch/m1?t=0&title=Movie')
  })

  it('past the end of the title: at the saved place', async () => {
    expect(await startOf('/watch/m1?t=99999999999')).toBe(240)
  })

  it('leaves the address of another page alone (the corner player)', async () => {
    window.history.replaceState(null, '', '#/library/l1?t=1')
    await open()
    setTime(video(), 75)
    await fire(video(), 'pause')
    expect(window.location.hash).toBe('#/library/l1?t=1')
  })
})

describe('the name of a player that its address opened', () => {
  it('is the title as soon as moss has said it, while the stream still loads, and nothing before', async () => {
    let answer: (title: never) => void = () => {}
    vi.mocked(loadFiles).mockResolvedValueOnce({ kind: 'movie', files: [] })
    vi.mocked(loadTitle).mockImplementationOnce(() => new Promise((done) => { answer = done as typeof answer }))
    vi.mocked(requestPlayback).mockImplementation(() => new Promise(() => {}))
    await open('/watch/m1')
    expect(document.querySelector('.pl-load-name')).toBeNull()
    expect(screen.queryByText('Playing')).toBeNull()
    answer({ kind: 'movie', movie: { id: 'm1', title: 'Heat', files: [] } } as never)
    await advance(0)
    expect(document.querySelector('.pl-load-name')).toHaveTextContent('Heat')
    expect(document.title).toBe('Heat')
  })

  it('names an episode with its series and number', async () => {
    vi.mocked(loadFiles).mockResolvedValueOnce({ kind: 'episode', files: [], seriesId: 's1' })
    vi.mocked(loadEpisode).mockResolvedValueOnce({ id: 'e1', series_id: 's1', season_id: 'z2', number: 3, title: 'Pilot', files: [] } as never)
    vi.mocked(loadSeries).mockResolvedValueOnce({ id: 's1', title: 'Lost', seasons: [{ id: 'z1', number: 1 }, { id: 'z2', number: 2 }] } as never)
    await open('/watch/e1')
    await advance(0)
    expect(document.title).toBe('Pilot · Lost · S2 E3')
  })
})

describe('a title that some members cannot open', () => {
  const asks = (phase: 'idle' | 'paused' = 'idle') => {
    const party = makeWatchParty({
      members: [makeMember()], memberId: 'u1:d1',
      room: makeRoom(phase === 'idle' ? { item_id: null, file_id: null, phase } : { item_id: 'm1', phase }),
      sharePrompt: { t: 'share_prompt', kind: 'item', users: [{ user_id: 'u2', name: 'Sam' }], item_id: 'm2', shareable: false },
    })
    party.send = vi.fn()
    party.dismissSharePrompt = vi.fn()
    return party
  }

  it('asks its host on the page where the title was picked, with no player open', async () => {
    const party = asks()
    await open('/title/m2', null, party)
    expect(screen.getByRole('alertdialog', { name: 'Share This Title' })).toHaveTextContent("Sam can't access this title.")
    expect(screen.queryByRole('button', { name: 'Share With Them' })).toBeNull() // moss says it cannot be shared
    fireEvent.click(screen.getByRole('button', { name: 'Continue Without Them' }))
    expect(party.send).toHaveBeenLastCalledWith({ t: 'next_decision', choice: 'without' })
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(party.send).toHaveBeenLastCalledWith({ t: 'next_decision', choice: 'stop' })
    expect(party.dismissSharePrompt).toHaveBeenCalledTimes(2)
  })

  it('asks about a person who wants to join, on the page of the room', async () => {
    const party = asks()
    party.sharePrompt = { t: 'share_prompt', kind: 'join', users: [{ user_id: 'u9', name: 'Kim' }], item_id: 'm2', shareable: true }
    await open('/watch-party', null, party)
    expect(screen.getByRole('alertdialog', { name: 'Share This Title' })).toHaveTextContent('Kim wants to join and cannot see this title.')
    fireEvent.click(screen.getByRole('button', { name: 'Share It' }))
    expect(party.send).toHaveBeenLastCalledWith({ t: 'share_decision', user_id: 'u9', allow: true })
    fireEvent.click(screen.getByRole('button', { name: 'Do Not Share' }))
    expect(party.send).toHaveBeenLastCalledWith({ t: 'share_decision', user_id: 'u9', allow: false })
    expect(party.dismissSharePrompt).toHaveBeenCalledTimes(2)
  })

  it('offers no way to share a title that cannot be shared', async () => {
    const party = asks()
    party.sharePrompt = { t: 'share_prompt', kind: 'join', users: [{ user_id: 'u9', name: 'Kim' }], item_id: 'm2', shareable: false }
    await open('/watch-party', null, party)
    expect(screen.queryByRole('button', { name: 'Share It' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Do Not Share' }))
    expect(party.send).toHaveBeenLastCalledWith({ t: 'share_decision', user_id: 'u9', allow: false })
  })

  it('asks once in the full player, which has its own prompt', async () => {
    await open(undefined, null, asks('paused'))
    expect(screen.getAllByRole('button', { name: 'Continue Without Them' })).toHaveLength(1)
    expect(document.querySelector('dialog')).toBeNull()
  })

  it('does not ask a member who is not the host', async () => {
    const party = asks()
    party.room = { ...party.room!, host: 'u9' }
    await open('/title/m2', null, party)
    expect(screen.queryByText(/can't access/)).toBeNull()
  })
})

describe('a person who is out of the room', () => {
  const removed = 'The host removed you from the room. You can join again when the host invites you.'
  const page = (path: string) => {
    const tree = () => (
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter initialEntries={[path]}><ToastProvider><PageFarewell /></ToastProvider></MemoryRouter>
      </QueryClientProvider>
    )
    const view = render(tree())
    farewellState.text = removed
    view.rerender(tree())
  }
  afterEach(() => { farewellState.text = null })

  it('reads it once on the Watch Party page, which has the words in place', () => {
    page('/watch-party')
    expect(screen.queryByText(removed)).toBeNull()
  })

  it('reads why on the page they are on', () => {
    page('/title/m1')
    expect(screen.getByText(removed)).toBeInTheDocument()
  })
})

describe('leaving a room', () => {
  /** The room `m1` plays in, with the real driver, and the way out. */
  async function inRoomWith(phase: 'paused' | 'playing', solo = false) {
    vi.spyOn(proto, 'buffered', 'get').mockReturnValue({ length: 1, start: () => 0, end: () => 600 }) // a start waits for the buffer
    const room = makeRoom({ item_id: 'm1', phase, position_ms: 100_000, anchor: Date.now() })
    const party = makeWatchParty({ room, inPlace: true })
    const clock = new Clock(() => Date.now())
    for (let i = 0; i < 5; i++) clock.sample(1000, 1000, 1000, 1000)
    const driver = new Driver({ send: () => true, refreshClock: () => {} }, clock)
    driver.warmUp = false
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const tree = (inIt: boolean) => (
      <QueryClientProvider client={client}>
        <WatchPartyContext.Provider value={inIt ? party : null}>
          <SyncContext.Provider value={inIt ? driver : null}>
            <MemoryRouter initialEntries={['/watch/m1?title=Movie']}><PlayerProvider><Where /></PlayerProvider></MemoryRouter>
          </SyncContext.Provider>
        </WatchPartyContext.Provider>
      </QueryClientProvider>
    )
    const view = render(tree(!solo))
    await advance(0)
    fake(video()).readyState = 4
    setTime(video(), 0)
    await fire(video(), 'loadedmetadata')
    await fire(video(), 'loadeddata')
    act(() => {
      driver.handle({ t: 'members', members: [makeMember()] })
      driver.handle({ t: 'welcome', member_id: 'u1:d1', user_id: 'u1', server_now: Date.now(), room })
    })
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    await advance(1000)
    if (solo) {
      await act(() => video().play())
      fireEvent.click(screen.getByRole('button', { name: 'Playback Speed' }))
      expect(screen.getByRole('button', { name: 'Playback Speed' })).not.toHaveTextContent(/^1×$/)
      view.rerender(tree(true))
      await advance(1000)
    }
    return async () => {
      view.rerender(tree(false))
      driver.dispose()
      await advance(FADE_MS + 1000)
    }
  }

  it('that is paused leaves the picture paused, where it was', async () => {
    const leave = await inRoomWith('paused')
    expect(video().paused).toBe(true)
    playMock.mockClear()
    await leave()
    expect(playMock).not.toHaveBeenCalled()
    expect(video().paused).toBe(true)
    expect(video().currentTime).toBe(100)
  })

  it('that plays leaves the picture playing', async () => {
    const leave = await inRoomWith('playing')
    expect(video().paused).toBe(false)
    const at = video().currentTime
    await leave()
    expect(video().paused).toBe(false)
    expect(video().currentTime).toBe(at)
  })

  it('leaves the picture at normal speed, and the speed button says so', async () => {
    const leave = await inRoomWith('playing', true)
    await leave()
    expect(video().playbackRate).toBe(1)
    expect(screen.getByRole('button', { name: 'Playback Speed' })).toHaveTextContent(/^1×$/)
  })
})

describe('a room that only the host controls', () => {
  const inRoom = (me: string, o: Partial<WatchParty['room'] & object> = {}) => makeWatchParty({
    room: makeRoom({ settings: { ...makeRoom().settings, control: 'host' }, host: 'u1', ...o }),
    memberId: me,
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })],
  })

  it('turns play, skip and seek off for a member', async () => {
    await opened('/watch/m1?title=Movie', inRoom('u2:d2'))
    for (const name of ['Back 10 seconds', 'Forward 10 seconds']) expect(screen.getByRole('button', { name })).toBeDisabled()
    expect(screen.getByRole('button', { name: /^(Play|Pause)$/ })).toBeDisabled()
    const seekBar = screen.getByRole('slider', { name: 'Seek' })
    expect(seekBar).toHaveAttribute('aria-disabled', 'true')
    expect(seekBar).toHaveAttribute('title', expect.stringMatching(/host/))
    // Volume stays the member's own.
    expect(screen.getByRole('button', { name: /mute/i })).toBeEnabled()
  })

  it.each([['Space', ' '], ['K', 'k'], ['J', 'j'], ['L', 'l'], ['Arrow left', 'ArrowLeft'], ['Arrow right', 'ArrowRight']])('%s tells a member why nothing happens', async (_name, key) => {
    await opened('/watch/m1?title=Movie', inRoom('u2:d2'))
    setTime(video(), 100)
    expect(screen.queryByText('Only the host can do this')).toBeNull()
    fireEvent.keyDown(root(), { key })
    expect(screen.getByText('Only the host can do this')).toBeTruthy()
    expect(video().currentTime).toBe(100)
  })

  it('the keys of the host say nothing', async () => {
    await opened('/watch/m1?title=Movie', inRoom('u1:d1'))
    fireEvent.keyDown(root(), { key: 'k' })
    fireEvent.keyDown(root(), { key: 'l' })
    expect(screen.queryByText('Only the host can do this')).toBeNull()
  })

  it('a member cannot seek by double-tapping', async () => {
    await opened('/watch/m1?title=Movie', inRoom('u2:d2'))
    mockVideoRect()
    setTime(video(), 100)
    tapVideo('touch', 800)
    await advance(50)
    tapVideo('touch', 800)
    await advance(DOUBLE_TAP_MS + 10)
    expect(video().currentTime).toBe(100)
  })
})

describe('previous and next episode controls', () => {
  const guide = {
    seasons: [{ number: 1, title: 'Season 1', episode_count: 3, available_count: 3 }],
    items: [
      { id: 'e1', series_id: 's1', season_id: 'z1', season_number: 1, number: 1, title: 'Pilot', availability: 'available', playable: true, thumb_url: '/api/v1/images/t1', files: [] },
      { id: 'e2', series_id: 's1', season_id: 'z1', season_number: 1, number: 2, title: 'Middle', availability: 'available', playable: true, thumb_url: '/api/v1/images/t2', files: [] },
      { id: 'e3', series_id: 's1', season_id: 'z1', season_number: 1, number: 3, title: 'Finale', availability: 'available', playable: true, thumb_url: '/api/v1/images/t3', files: [] },
    ],
  }
  beforeEach(() => {
    vi.mocked(loadFiles).mockResolvedValue({ kind: 'episode', files: [] } as never)
    vi.mocked(loadEpisode).mockResolvedValue({ id: 'e2', series_id: 's1', season_id: 'z1', season_number: 1, number: 2, title: 'Middle', files: [] } as never)
    vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  })
  afterEach(() => {
    vi.mocked(loadFiles).mockReset().mockImplementation(async () => ({ kind: 'movie', files: [] }))
    vi.mocked(loadEpisode).mockReset().mockResolvedValue({ id: 'e1', series_id: 's1', season_id: 'z1', season_number: 1, number: 1, title: 'One', files: [] } as never)
    vi.mocked(loadSeriesEpisodes).mockReset().mockResolvedValue({ seasons: [], items: [] } as never)
  })

  it('shows disabled bounds at first/last episode, steps via click or Shift+N/P, and opens a hover card at once', async () => {
    answerWith({ resume_position_ms: 240_000 })
    await opened('/watch/e2?title=Middle')
    const prevBtn = screen.getByRole('button', { name: 'Previous Episode: S1 E1 · Pilot' })
    const nextBtn = screen.getByRole('button', { name: 'Next Episode: S1 E3 · Finale' })
    expect(prevBtn).toBeEnabled()
    expect(nextBtn).toBeEnabled()

    // A touch opens no card. A mouse on Next shows it at once, with the thumbnail and Season X · Episode Y.
    fireEvent.pointerEnter(nextBtn, { pointerType: 'touch' })
    expect(root().querySelector('.pl-ep-card')).toBeNull()
    fireEvent.pointerLeave(nextBtn)
    fireEvent.pointerEnter(nextBtn, { pointerType: 'mouse' })
    const card = root().querySelector<HTMLElement>('.pl-ep-card')!
    expect(card).toBeInTheDocument()
    expect(card).toHaveTextContent('Season 1 · Episode 3')
    expect(card).toHaveTextContent('Finale')
    expect(card.querySelector('img')?.getAttribute('src')).toContain('/api/v1/images/t3')
    fireEvent.pointerLeave(nextBtn)
    expect(root().querySelector('.pl-ep-card')).toBeNull()

    // Clicking Next navigates to e3 where Next is disabled as Last episode.
    fireEvent.click(nextBtn)
    await advance(0)
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/e3')
    // A step starts at the beginning, also in an episode that was partly watched.
    fake(video()).duration = 600
    await fire(video(), 'loadedmetadata')
    expect(video().currentTime).toBe(0)
    await fire(video(), 'loadeddata')
    await advance(0)
    expect(screen.getByRole('button', { name: 'Next Episode' })).toBeDisabled()
    expect(screen.getByRole('button', { name: 'Previous Episode: S1 E2 · Middle' })).toBeEnabled()

    // Shift+P navigates back to e2.
    fireEvent.keyDown(root(), { key: 'P', shiftKey: true })
    await advance(0)
    expect(screen.getByTestId('where')).toHaveTextContent('/watch/e2')
  })

  it('in a Watch Party room sends set_item for the host and disables episode stepping for guests', async () => {
    const guestRoom = makeWatchParty({
      room: makeRoom({ item_id: 'e2', host: 'u1' }),
      memberId: 'u2:d2',
      members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })],
    })
    await opened('/watch/e2?title=Middle', guestRoom)
    expect(screen.getByRole('button', { name: /Previous Episode/ })).toBeDisabled()
    expect(screen.getByRole('button', { name: /Next Episode/ })).toBeDisabled()
    cleanup()

    const send = vi.fn()
    const hostRoom = makeWatchParty({
      room: makeRoom({ item_id: 'e2', host: 'u1' }),
      memberId: 'u1:d1',
      members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })],
      send,
    })
    await opened('/watch/e2?title=Middle', hostRoom)
    fireEvent.click(screen.getByRole('button', { name: 'Next Episode: S1 E3 · Finale' }))
    expect(send).toHaveBeenCalledWith({ t: 'set_item', item_id: 'e3' })
  })

  it('reloading on /watch/:id for the room item auto-claims, sends here, and sends clear_item when host closes', async () => {
    const send = vi.fn()
    farewellState.auto = true
    farewellState.claim.mockClear()
    try {
      const hostRoom = makeWatchParty({
        room: makeRoom({ item_id: 'e2', host: 'u1' }),
        memberId: 'u1:d1',
        members: [makeMember({ id: 'u1:d1', user_id: 'u1', name: 'Admin' })],
        send,
      })
      await opened('/watch/e2?title=Middle', hostRoom, ['/'])
      expect(farewellState.claim).toHaveBeenCalled()
      expect(send).toHaveBeenCalledWith({ t: 'here', auto: true }) // nobody asked: another device that watches keeps the place
      expect(send).not.toHaveBeenCalledWith({ t: 'away' })
      // Closing as host must clear the room item instead of leaving a ghost title.
      vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
      fireEvent.click(screen.getByRole('button', { name: 'Back' }))
      await advance(10)
      expect(send).toHaveBeenCalledWith({ t: 'clear_item' })
      expect(screen.getByTestId('where').textContent).toBe('/watch-party') // the room's title: back to the room
    } finally {
      farewellState.auto = false
    }
  })

  it("Back and Escape on the room's title, in the room, go to the Watch Party page and keep the stream: no clear_item, no question", async () => {
    for (const how of ['Back', 'Escape'] as const) {
      const send = vi.fn()
      const hostRoom = makeWatchParty({
        room: makeRoom({ item_id: 'e2', host: 'u1' }),
        memberId: 'u1:d1',
        members: [makeMember({ id: 'u1:d1', user_id: 'u1', name: 'Admin' })],
        send,
      })
      await opened('/watch/e2?title=Middle', hostRoom, ['/watch-party'])
      const el = video()
      vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
      if (how === 'Back') fireEvent.click(screen.getByRole('button', { name: 'Back' }))
      else fireEvent.keyDown(root(), { key: 'Escape' })
      await advance(10)
      expect(screen.queryByRole('alertdialog', { name: 'Close the player?' }), how).toBeNull()
      expect(screen.getByTestId('where').textContent, how).toBe('/watch-party')
      expect(send, how).not.toHaveBeenCalledWith({ t: 'clear_item' })
      expect(send, how).not.toHaveBeenCalledWith({ t: 'away' })
      expect(video(), how).toBe(el) // the same element plays on: nothing reloads
      expect(root().getAttribute('data-mode'), how).not.toBe('full')
      cleanup()
    }
  })

  it("closing the room's title goes to the Watch Party page, not to the page it was opened from; another title goes back", async () => {
    const room = () => makeWatchParty({ room: makeRoom({ item_id: 'm1', host: 'u1' }), memberId: 'u2:d2', members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })] })
    await opened('/watch/m1?title=Movie', room(), ['/title/m9'])
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
    fireEvent.click(screen.getByRole('button', { name: 'Back' }))
    await advance(0)
    expect(screen.getByTestId('where').textContent).toBe('/watch-party')
    cleanup()
    await opened('/watch/m2?title=Other', room(), ['/title/m9'])
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
    fireEvent.click(screen.getByRole('button', { name: 'Back' }))
    await advance(0)
    expect(screen.getByTestId('where').textContent).toBe('/title/m9')
  })

  it.each([['Minimise to a Small Window', 'mini'], ['Back', null]])('%s on a player opened by a link stays in the app: the page before it belongs to another site', async (name, mode) => {
    await opened('/watch/m1?title=Movie', null, ['/title/another-site'])
    vi.spyOn(window.history, 'length', 'get').mockReturnValue(5)
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 0 }) // the router's first entry
    fireEvent.click(screen.getByRole('button', { name }))
    await advance(0)
    expect(screen.getByTestId('where').textContent).toBe('/')
    expect(document.querySelector('.pl')?.getAttribute('data-mode') ?? null).toBe(mode)
  })

  it('exits stacked /watch/* history entries in a single stop', async () => {
    await opened('/watch/m1?title=Movie', null, ['/', '/watch/m1?title=Movie', '/watch/m1?title=Movie'])
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 3 })
    fireEvent.click(screen.getByRole('button', { name: 'Back' }))
    await advance(0)
    expect(screen.getByTestId('where')).toHaveTextContent('/')
  })

  it('prevents viewport touchmove and wheel rubber-banding on the player picture while allowing menus and sliders to scroll', async () => {
    await opened('/watch/m1?title=Movie')
    const onVideo = new Event('touchmove', { bubbles: true, cancelable: true })
    video().dispatchEvent(onVideo)
    expect(onVideo.defaultPrevented).toBe(true)

    const onWheel = new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaY: 40 })
    video().dispatchEvent(onWheel)
    expect(onWheel.defaultPrevented).toBe(true)

    const slider = screen.getByRole('slider', { name: 'Volume' })
    const onSlider = new Event('touchmove', { bubbles: true, cancelable: true })
    slider.dispatchEvent(onSlider)
    expect(onSlider.defaultPrevented).toBe(false)
  })
})

describe('the corner card over a dialog', () => {
  // jsdom does not know `:modal`. The shim's showModal is the only way a dialog opens here.
  beforeEach(() => {
    const matches = HTMLElement.prototype.matches
    vi.spyOn(HTMLDialogElement.prototype, 'matches').mockImplementation(function (this: HTMLDialogElement, selector: string) { return selector === ':modal' ? this.open : matches.call(this, selector) })
  })
  afterEach(() => { vi.mocked(HTMLDialogElement.prototype.matches).mockRestore() })
  /** The browser's Back, and a sheet that is a native modal dialog, as every sheet and dialog of the app is. */
  function Under() {
    const navigate = useNavigate()
    const [sheets, setSheets] = useState(0)
    return (
      <>
        <button type="button" onClick={() => void navigate(-1)}>Browser back</button>
        <button type="button" onClick={() => setSheets((n) => n + 1)}>Open sheet</button>
        <button type="button" onClick={() => setSheets((n) => n - 1)}>Close sheet</button>
        {sheets > 0 && <Drawer title="Title" onClose={() => setSheets(0)}>
          <button type="button">Sheet button</button>
          {sheets > 1 && <Drawer title="Info" onClose={() => setSheets(1)}>Info</Drawer>}
        </Drawer>}
      </>
    )
  }
  const press = async (name: string) => { fireEvent.click(screen.getByRole('button', { name, hidden: true })); await advance(0) }
  const sheet = (name: string) => screen.getByRole('dialog', { name })
  const controls = () => screen.getByRole('group', { name: 'Mini Player' })
  async function playing() {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    render(<QueryClientProvider client={client}><MemoryRouter initialEntries={['/title/m1', '/watch/m1?title=Movie']} initialIndex={1}><PlayerProvider><Where /><Under /></PlayerProvider></MemoryRouter></QueryClientProvider>)
    await advance(0)
    fake(video()).readyState = 4
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
  }

  it.each([['the browser Back', 'Browser back'], ['Minimise', 'Minimise to a Small Window']])('after %s onto a sheet, the controls are inside the sheet and work, and the video stays where it is', async (_, leave) => {
    await playing()
    vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 1 })
    const el = video(), parent = el.parentElement
    await press('Open sheet') // the page under the player draws its sheet again as the player leaves it
    await press(leave)
    expect(screen.getByTestId('where').textContent).toBe('/title/m1')
    expect(root()).toHaveAttribute('data-mode', 'mini')
    // Outside the open modal dialog everything is inert: a button there cannot be pressed.
    expect(sheet('Title')).toContainElement(controls())
    expect(within(root()).queryByRole('button', { name: 'Close' })).toBeNull() // one set of controls
    fireEvent.click(within(controls()).getByRole('button', { name: 'Pause' }))
    expect(fake(el).paused).toBe(true)
    fireEvent.click(within(controls()).getByRole('button', { name: 'Play' }))
    expect(fake(el).paused).toBe(false)
    expect(video()).toBe(el)
    expect(el.parentElement).toBe(parent)
  })

  it('follows a second dialog, goes back when that one closes, and is on the page again when the sheet closes', async () => {
    await playing()
    await press('Browser back')
    expect(screen.queryByRole('group', { name: 'Mini Player' })).toBeNull()
    await press('Open sheet')
    expect(sheet('Title')).toContainElement(controls())
    await press('Open sheet')
    expect(sheet('Info')).toContainElement(controls())
    await press('Close sheet')
    expect(sheet('Title')).toContainElement(controls())
    await press('Close sheet')
    expect(screen.queryByRole('group', { name: 'Mini Player' })).toBeNull()
    expect(within(root()).getByRole('button', { name: 'Pause' })).toBeInTheDocument()
    expect(fake(video()).paused).toBe(false)
  })

  it('Close on the card ends the stream and leaves the sheet; a click on the picture opens the player', async () => {
    await playing()
    await press('Browser back')
    await press('Open sheet')
    fireEvent.click(controls())
    await advance(0)
    expect(root()).toHaveAttribute('data-mode', 'full')
    await press('Browser back')
    fireEvent.click(within(controls()).getByRole('button', { name: 'Close' }))
    await advance(0)
    expect(document.querySelector('video')).toBeNull()
    expect(sheet('Title')).toBeInTheDocument()
  })
})

describe('the stage', () => {
  /** The Watch Party page's screen: a slot for `item`, that can be taken off the page, and a button that starts `m1` on it. */
  function Page({ item }: { item: string | null }) {
    const [shown, setShown] = useState(true)
    const play = useRawPlay()
    const navigate = useNavigate()
    return (
      <>
        <button type="button" onClick={() => play({ id: 'm1', title: 'Movie' })}>Watch Here</button>
        <button type="button" onClick={() => play({ id: 'm1', title: 'Movie', page: true })}>Open Player</button>
        <button type="button" onClick={() => setShown(false)}>Leave page</button>
        <button type="button" onClick={() => void navigate(-1)}>Browser back</button>
        {shown && <StageSlot item={item}>{<span>Nothing yet</span>}</StageSlot>}
      </>
    )
  }
  async function onPage(item: string | null = 'm1', watchParty: WatchParty | null = null, sync: RoomSync | null = null) {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const tree = (value: WatchParty | null) => (
      <QueryClientProvider client={client}>
        <WatchPartyContext.Provider value={value}>
          <SyncContext.Provider value={sync}>
            <MemoryRouter initialEntries={['/watch-party']}><PlayerProvider><Where /><Page item={item} /></PlayerProvider></MemoryRouter>
          </SyncContext.Provider>
        </WatchPartyContext.Provider>
      </QueryClientProvider>
    )
    const view = render(tree(watchParty))
    await advance(0)
    return (next: WatchParty) => view.rerender(tree(next))
  }
  /** On the page, with `m1` playing on the stage and the opening over. */
  async function playing(watchParty: WatchParty | null = null, sync: RoomSync | null = null) {
    await onPage('m1', watchParty, sync)
    fireEvent.click(screen.getByRole('button', { name: 'Watch Here' }))
    await advance(0)
    fake(video()).readyState = 4
    await fire(video(), 'loadeddata')
    if (sync) await act(() => video().play()) // the room starts the picture
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    expect(root()).toHaveAttribute('data-mode', 'stage')
  }
  const inRoom = (me: string) => makeWatchParty({
    room: makeRoom({ settings: { ...makeRoom().settings, control: 'host' }, host: 'u1' }),
    memberId: me,
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })],
  })
  const middle = () => within(root().querySelector<HTMLElement>('.pl-mid')!)

  it('Watch here starts the stream on the page, in the stage, without the player page', async () => {
    await onPage()
    expect(screen.getByText('Nothing yet')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Watch Here' }))
    await advance(0)
    expect(root()).toHaveAttribute('data-mode', 'stage')
    expect(screen.getByTestId('where').textContent).toBe('/watch-party')
    expect(screen.queryByText('Nothing yet')).toBeNull() // the player covers the slot: its stand-in is gone
    expect(within(root()).getByRole('button', { name: 'Fullscreen' })).toBeTruthy()
    expect(within(root()).getByRole('button', { name: 'Open Player' })).toBeTruthy()
  })

  it('leaving the page puts the same stream in the corner, and a title the stage is not for opens the player page', async () => {
    await onPage()
    fireEvent.click(screen.getByRole('button', { name: 'Watch Here' }))
    await advance(0)
    const el = video()
    fireEvent.click(screen.getByRole('button', { name: 'Leave page' }))
    await advance(0)
    expect(root()).toHaveAttribute('data-mode', 'mini')
    expect(video()).toBe(el) // the same element: it did not start again
    cleanup()
    await onPage('m2')
    fireEvent.click(screen.getByRole('button', { name: 'Watch Here' }))
    await advance(0)
    expect(root()).toHaveAttribute('data-mode', 'full')
    expect(screen.getByTestId('where').textContent).toBe('/watch/m1')
  })

  it('a take-over by another device of the person closes the player and its stream, and never clears the title of the room', async () => {
    for (const how of ['player page', 'stage'] as const) {
      const send = vi.fn()
      farewellState.release.mockClear()
      vi.mocked(stopPlayback).mockClear()
      answerWith({ session_id: 's9' })
      const room = (o: Partial<WatchParty>) => makeWatchParty({ room: makeRoom({ item_id: 'm1', host: 'u1' }), memberId: 'u1:d1', members: [makeMember()], send, ...o })
      const tree = await onPage('m1', room({}))
      fireEvent.click(screen.getByRole('button', { name: how === 'stage' ? 'Watch Here' : 'Open Player' }))
      await advance(0)
      expect(send, how).toHaveBeenCalledWith({ t: 'here', auto: false })
      tree(room({ takenOver: 1, members: [makeMember({ id: 'u1:phone' })] }))
      await advance(10)
      expect(document.querySelector('video'), how).toBeNull()
      expect(stopPlayback, how).toHaveBeenCalledWith('s9')
      expect(screen.getByTestId('where').textContent, how).toBe('/watch-party')
      expect(farewellState.release, how).toHaveBeenCalledTimes(1)
      expect(send, how).not.toHaveBeenCalledWith({ t: 'clear_item' })
      expect(send, how).toHaveBeenLastCalledWith({ t: 'away' })
      cleanup()
    }
  })

  it('Open player before the stage has the stream goes straight to the player page', async () => {
    await onPage()
    fireEvent.click(screen.getByRole('button', { name: 'Open Player' }))
    await advance(0)
    expect(screen.getByTestId('where').textContent).toBe('/watch/m1')
    expect(root()).toHaveAttribute('data-mode', 'full')
  })

  it('Open player from the stage opens the player page with the same stream', async () => {
    await onPage()
    fireEvent.click(screen.getByRole('button', { name: 'Watch Here' }))
    await advance(0)
    const el = video()
    fireEvent.click(within(root()).getByRole('button', { name: 'Open Player' }))
    await advance(0)
    expect(screen.getByTestId('where').textContent).toBe('/watch/m1')
    expect(root()).toHaveAttribute('data-mode', 'full')
    expect(video()).toBe(el)
  })

  it('has the middle controls of the full player, and they work for the host', async () => {
    await playing(inRoom('u1:d1'))
    setTime(video(), 100)
    fireEvent.click(middle().getByRole('button', { name: 'Forward 10 seconds' }))
    expect(video().currentTime).toBe(110)
    expect(root().querySelector('.pl-mid .pl-tally')).toHaveTextContent('+10s')
    fireEvent.click(middle().getByRole('button', { name: 'Back 10 seconds' }))
    expect(video().currentTime).toBe(100)
    fireEvent.click(middle().getByRole('button', { name: 'Pause' }))
    expect(video().paused).toBe(true)
    fireEvent.click(middle().getByRole('button', { name: 'Play' }))
    expect(video().paused).toBe(false)
    // There is one Play or Pause: the one in the middle.
    expect(screen.getAllByRole('button', { name: /^(Play|Pause)$/ })).toHaveLength(1)
  })

  it('refuses a member without control of the room, as the full player does', async () => {
    await playing(inRoom('u2:d2'))
    for (const name of ['Back 10 seconds', 'Pause', 'Forward 10 seconds']) {
      expect(middle().getByRole('button', { name })).toBeDisabled()
      expect(middle().getByRole('button', { name })).toHaveAttribute('title', 'Only the host can do this')
    }
    expect(screen.getByRole('slider', { name: 'Seek' })).toHaveAttribute('aria-disabled', 'true')
    expect(screen.getByRole('button', { name: 'Mute' })).toBeEnabled()
    mockVideoRect()
    setTime(video(), 100)
    for (const pointer of ['mouse', 'touch'] as const) {
      tapVideo(pointer, 800)
      await advance(50)
      tapVideo(pointer, 800)
      await advance(DOUBLE_TAP_MS + 10)
    }
    expect(video().currentTime).toBe(100)
    expect(video().paused).toBe(false)
  })

  it('a click on the picture does not pause, and a double click on a side seeks, as in the full player', async () => {
    await playing()
    mockVideoRect()
    setTime(video(), 100)
    tapVideo('mouse', 500)
    await advance(DOUBLE_TAP_MS + 10)
    expect(video().paused).toBe(false)
    tapVideo('mouse', 800)
    await advance(100)
    tapVideo('mouse', 800)
    expect(video().currentTime).toBe(110)
  })

  it('has the Cast button at the top right, while there is a screen to cast to', async () => {
    let found: (can: boolean) => void = () => {}
    const prompt = vi.fn(() => Promise.resolve())
    const remote = { watchAvailability: (cb: typeof found) => { found = cb; return Promise.resolve(1) }, cancelWatchAvailability: () => Promise.resolve(), prompt }
    Object.defineProperty(HTMLMediaElement.prototype, 'remote', { configurable: true, get: () => remote })
    try {
      await playing()
      expect(screen.queryByRole('button', { name: 'Cast' })).toBeNull()
      act(() => found(true))
      fireEvent.click(within(root().querySelector<HTMLElement>('.pl-head')!).getByRole('button', { name: 'Cast' }))
      expect(prompt).toHaveBeenCalledOnce()
    } finally { delete (HTMLMediaElement.prototype as unknown as { remote?: unknown }).remote }
  })

  it('hides the controls after the idle time; a mouse move, a key and focus on a control bring them back', async () => {
    await playing()
    const hidden = async () => { await advance(IDLE_WAIT); expect(root()).not.toHaveAttribute('data-up') }
    expect(root()).toHaveAttribute('data-up')
    await hidden()
    fireEvent.pointerMove(root(), { pointerType: 'mouse' })
    expect(root()).toHaveAttribute('data-up')
    await hidden()
    act(() => within(root()).getByRole('button', { name: 'Open Player' }).focus())
    expect(root()).toHaveAttribute('data-up')
    await hidden()
    fireEvent.keyDown(within(root()).getByRole('button', { name: 'Open Player' }), { key: 'Tab' })
    expect(root()).toHaveAttribute('data-up')
  })

  it('takes none of the keyboard shortcuts of the full player', async () => {
    await playing()
    setTime(video(), 100)
    for (const k of [' ', 'k', 'j', 'l', 'ArrowRight', 'm', 'f', 'i', '?', 'Escape']) key(k)
    await advance(0)
    expect(video().paused).toBe(false)
    expect(video().muted).toBe(false)
    expect(video().currentTime).toBe(100)
    expect(root()).toHaveAttribute('data-mode', 'stage')
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  it('Open player while the room plays: the room never stops the picture, and the opening still ends in Pause', async () => {
    const sync: RoomSync = { attach: vi.fn(), release: vi.fn(() => undefined), startsAt: () => undefined, userPlay: vi.fn(() => Promise.resolve()), userPause: vi.fn(), userSeek: vi.fn(), userSkip: vi.fn(() => 0) }
    await playing(inRoom('u1:d1'), sync)
    fireEvent.click(within(root()).getByRole('button', { name: 'Open Player' }))
    await advance(OPENING_MS)
    expect(root()).toHaveAttribute('data-mode', 'full')
    expect(video().paused).toBe(false)
    expect(root()).not.toHaveAttribute('data-opening')
    expect(middle().getByRole('button', { name: 'Pause' })).toBeEnabled()
    expect(sync.userPause).not.toHaveBeenCalled()
  })

  describe('full screen', () => {
    let inFull: Element | null = null
    const leave = vi.fn(() => { inFull = null; return Promise.resolve() })
    const enter = vi.fn((): Promise<void> => { inFull = enter.mock.contexts.at(-1) as Element; return Promise.resolve() })
    const doc = document as unknown as Record<string, unknown>
    beforeEach(() => {
      inFull = null
      leave.mockClear()
      enter.mockClear()
      Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => inFull })
      Object.defineProperty(document, 'fullscreenEnabled', { configurable: true, value: true })
      doc.exitFullscreen = leave
      HTMLElement.prototype.requestFullscreen = enter
    })
    afterEach(() => {
      for (const name of ['fullscreenElement', 'fullscreenEnabled', 'exitFullscreen']) delete doc[name]
      delete (HTMLElement.prototype as Partial<HTMLElement>).requestFullscreen
    })

    it('one click opens the player page and then enters full screen; leaving full screen shows the player page', async () => {
      await playing()
      const el = video()
      fireEvent.click(screen.getByRole('button', { name: 'Fullscreen' }))
      // In the click itself: a browser refuses full screen later.
      expect(enter).toHaveBeenCalledOnce()
      expect(inFull).toBe(root())
      await advance(0)
      expect(screen.getByTestId('where').textContent).toBe('/watch/m1')
      expect(root()).toHaveAttribute('data-mode', 'full')
      expect(video()).toBe(el)
      expect(leave).not.toHaveBeenCalled()
      inFull = null
      await fire(document.documentElement, 'fullscreenchange')
      expect(root()).toHaveAttribute('data-mode', 'full')
    })

    it("the browser's own Back from a full screen player leaves full screen, and the stream goes on on the stage", async () => {
      await playing()
      const el = video()
      fireEvent.click(screen.getByRole('button', { name: 'Fullscreen' }))
      await advance(0)
      fireEvent.click(screen.getByRole('button', { name: 'Browser back' }))
      await advance(0)
      expect(screen.getByTestId('where').textContent).toBe('/watch-party')
      expect(leave).toHaveBeenCalledOnce()
      expect(root()).toHaveAttribute('data-mode', 'stage')
      expect(video()).toBe(el)
    })
  })
})

describe('what the next episode of the series keeps', () => {
  const sub = (number: number, language: string, more: object = {}) => ({ type: 'subtitle', number, codec: 'subrip', language, default: false, forced: false, ...more })
  const EN_DE = [sub(1, 'en', { title: 'English' }), sub(2, 'de')]
  /** The subtitle tracks of the one file of each episode. */
  let tracks: Record<string, object[]>
  let seriesOf: (id: string) => string
  const fileOf = (id: string) => ({ id: `f-${id}`, playable: true, tracks: [{ type: 'video', number: 1, codec: 'h264', width: 1920, height: 1080 }, { type: 'audio', number: 1, codec: 'aac', language: 'ja' }, ...(tracks[id] ?? [])] })
  const ids = ['e1', 'e2', 'e3', 'e4']
  beforeEach(() => {
    tracks = { e1: EN_DE, e2: [sub(1, 'de'), sub(2, 'en')], e3: [sub(1, 'en')], e4: [sub(1, 'fr'), sub(2, 'en'), sub(3, 'de')] }
    seriesOf = () => 's1'
    vi.mocked(loadFiles).mockImplementation(async (id) => ({ kind: 'episode', files: [fileOf(id)], seriesId: seriesOf(id) }) as never)
    vi.mocked(loadSeriesEpisodes).mockResolvedValue({
      seasons: [{ number: 1, title: 'Season 1', episode_count: 4, available_count: 4 }],
      items: ids.map((id, i) => ({ id, series_id: 's1', season_id: 'z1', season_number: 1, number: i + 1, title: id, availability: 'available', playable: true, files: [] })),
    } as never)
    vi.mocked(requestPlayback).mockImplementation(async (id, choice) => ({
      url: `/stream/${id}.m3u8`, mode: 'remux', file_id: `f-${id}`, segments: NO_SEGMENTS, tracks: { audio: 1, subtitle: choice?.subtitle && 'track' in choice.subtitle ? choice.subtitle.track : 0 }, subtitle: null,
      next_episode: { ...NEXT, id: ids[ids.indexOf(id) + 1] ?? 'e9' }, next_missing: null,
    }) as never)
  })
  afterEach(() => {
    vi.mocked(loadFiles).mockReset().mockImplementation(async () => ({ kind: 'movie', files: [] }))
    vi.mocked(loadSeriesEpisodes).mockReset().mockResolvedValue({ seasons: [], items: [] } as never)
    vi.mocked(loadSubtitle).mockReset().mockResolvedValue(null)
    window.history.replaceState(null, '', '/')
  })
  const pick = (name: RegExp | string) => {
    key('a')
    fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
    fireEvent.click(screen.getByRole('menuitemradio', { name }))
    key('Escape')
  }
  const speedButton = () => screen.getByRole('button', { name: 'Playback Speed' })
  const next = async () => {
    fireEvent.click(screen.getByRole('button', { name: /^Next Episode/ }))
    await advance(0)
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
  }
  /** The subtitle of the first request for an episode. */
  const asked = (id: string) => vi.mocked(requestPlayback).mock.calls.find(([x]) => x === id)?.[1]?.subtitle

  it('the subtitles go along by language, also past an episode that has none in it', async () => {
    await opened('/watch/e1?title=One')
    pick(/German/)
    await next()
    expect(asked('e2')).toEqual({ track: 1, fileId: 'f-e2' })
    await next()
    expect(asked('e3')).toBeUndefined() // no German: the usual choice
    expect(root()).not.toHaveTextContent(/subtitles|track/i)
    await next()
    expect(asked('e4')).toEqual({ track: 3, fileId: 'f-e4' })
  })

  it('off stays off', async () => {
    await opened('/watch/e1?title=One')
    pick('Off')
    await next()
    expect(asked('e2')).toEqual({ off: true })
    await next()
    expect(asked('e3')).toEqual({ off: true })
  })

  it('without a choice, the settings decide in the next episode too, at normal speed', async () => {
    await opened('/watch/e1?title=One')
    await next()
    expect(vi.mocked(requestPlayback).mock.calls.at(-1)).toEqual(['e2', { quality: 'auto', subtitle: undefined, audio: undefined, fileId: undefined }])
    expect(video().playbackRate).toBe(1)
  })

  it('a choice that is saved for this episode goes along', async () => {
    vi.mocked(loadSubtitle).mockImplementation(async (id) => (id === 'e1' ? { pick: { track: 2 }, fileId: 'f-e1' } : null))
    await opened('/watch/e1?title=One')
    expect(asked('e1')).toEqual({ track: 2, fileId: 'f-e1' })
    await next()
    expect(asked('e2')).toEqual({ track: 1, fileId: 'f-e2' })
  })

  it('the speed goes along, and the button and the picture agree', async () => {
    await opened('/watch/e1?title=One')
    fireEvent.click(speedButton())
    await next()
    expect(speedButton()).toHaveTextContent(/^1.25×$/)
    expect([video().playbackRate, video().defaultPlaybackRate]).toEqual([1.25, 1.25])
  })

  it('a speed set outside the page shows on the button', async () => {
    await opened('/watch/e1?title=One')
    await act(async () => { video().playbackRate = 1.5; video().dispatchEvent(new Event('ratechange')) })
    expect(speedButton()).toHaveTextContent(/^1.5×$/)
  })

  it('Up Next keeps them too', async () => {
    await opened('/watch/e1?title=One')
    pick(/German/)
    fireEvent.click(speedButton())
    await fire(video(), 'ended')
    fireEvent.click(screen.getByRole('button', { name: 'Play Now' }))
    await advance(0)
    expect(asked('e2')).toEqual({ track: 1, fileId: 'f-e2' })
    expect(video().playbackRate).toBe(1.25)
  })

  it('when moss picks between several files, the track is picked after its answer', async () => {
    vi.mocked(loadFiles).mockImplementation(async (id) => ({ kind: 'episode', files: [...(id === 'e2' ? [{ id: 'other', playable: true, tracks: [sub(5, 'de')] }] : []), fileOf(id)], seriesId: 's1' }) as never)
    await opened('/watch/e1?title=One')
    pick(/German/)
    await next()
    expect(asked('e2')).toBeUndefined()
    expect(vi.mocked(requestPlayback).mock.calls.at(-1)![1]).toMatchObject({ subtitle: { track: 1, fileId: 'f-e2' } })
  })

  it('a reload of the player page keeps them', async () => {
    window.history.replaceState(null, '', '/#/watch/e1?title=One')
    await opened('/watch/e1?title=One')
    pick(/German/)
    fireEvent.click(speedButton())
    const address = window.location.hash.slice(1)
    cleanup()
    vi.mocked(requestPlayback).mockClear()
    await opened(address)
    expect(asked('e1')).toEqual({ track: 2, fileId: 'f-e1' })
    expect(video().playbackRate).toBe(1.25)
  })

  it('another Play starts with its own subtitles at normal speed', async () => {
    function Other() { const play = useRawPlay(); return <button type="button" onClick={() => play({ id: 'e2', title: 'Two' })}>Other</button> }
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><MemoryRouter initialEntries={['/watch/e1?title=One']}><PlayerProvider><Other /></PlayerProvider></MemoryRouter></QueryClientProvider>)
    await advance(0)
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    pick(/German/)
    fireEvent.click(speedButton())
    fireEvent.click(screen.getByText('Other'))
    await advance(0)
    expect(asked('e2')).toBeUndefined()
    expect(video().playbackRate).toBe(1)
  })

  it.each([['the same series', 's1', { track: 1, fileId: 'f-e2' }], ['another series', 's2', undefined]])('a room that goes on to %s: own subtitles, never the speed', async (_what, series, expected) => {
    seriesOf = (id) => (id === 'e1' ? 's1' : series)
    const inRoom = (item: string) => makeWatchParty({ room: makeRoom({ item_id: item, host: 'u1' }), memberId: 'u1:d1', members: [makeMember()], send: vi.fn() })
    function Bridge() { const play = useRawPlay(); return <button type="button" onClick={() => play({ id: 'e2', title: 'Two', auto: true })}>Room goes on</button> }
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const tree = (room: WatchParty | null) => <QueryClientProvider client={client}><WatchPartyContext.Provider value={room}><MemoryRouter initialEntries={['/watch/e1?title=One']}><PlayerProvider><Bridge /></PlayerProvider></MemoryRouter></WatchPartyContext.Provider></QueryClientProvider>
    const view = render(tree(null))
    await advance(0)
    await fire(video(), 'loadeddata')
    await advanceUntil(() => !root().hasAttribute('data-opening'), OPENING_MS)
    fireEvent.click(speedButton())
    pick(/German/)
    view.rerender(tree(inRoom('e1')))
    await advance(0)
    expect(video().playbackRate).toBe(1)
    view.rerender(tree(inRoom('e2')))
    fireEvent.click(screen.getByText('Room goes on'))
    await advance(0)
    expect(asked('e2')).toEqual(expected)
    expect(video().playbackRate).toBe(1)
    view.rerender(tree(null))
    await advance(0)
    expect(video().playbackRate).toBe(1) // the room leaves the player at normal speed
  })
})
