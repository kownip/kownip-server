import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError, NetworkError } from '@kow/shared'
import { attachPlayback } from '../engine'
import { UNAVAILABLE } from '../startFailure'
import { Clock } from '../../watch-party/clock'
import { Driver } from '../../watch-party/driver'
import { makeMember, makeRoom } from '../../watch-party/testing'
import { PlayerController, type PlayerOptions } from './PlayerController'

vi.mock('../engine', async (original) => ({ ...(await original<object>()), attachPlayback: vi.fn() }))

/** Counts the listeners that are on a target now, also those that a signal removes. */
function count<T extends EventTarget>(target: T): T & { listeners: number } {
  const t = target as T & { listeners: number }
  t.listeners = 0
  const add = target.addEventListener.bind(target)
  const remove = target.removeEventListener.bind(target)
  t.addEventListener = (type: string, cb: EventListenerOrEventListenerObject | null, o?: boolean | AddEventListenerOptions) => {
    t.listeners++
    if (typeof o === 'object' && o.signal) o.signal.addEventListener('abort', () => { t.listeners-- })
    add(type, cb, o)
  }
  t.removeEventListener = (type: string, cb: EventListenerOrEventListenerObject | null, o?: boolean | EventListenerOptions) => { t.listeners--; remove(type, cb, o) }
  return t
}

/** The video element, as far as the controller reads it. */
class FakeVideo extends EventTarget {
  paused = true
  currentTime = 0
  duration = 600
  readyState = 4
  videoHeight = 2160
  seeking = false
  muted = false
  volume = 1
  playbackRate = 1
  defaultPlaybackRate = 1
  error: MediaError | null = null
  buffered = { length: 1, start: () => 0, end: () => 30 }
  playRejects = 0
  play = vi.fn((): Promise<void> => {
    if (this.playRejects > 0) { this.playRejects--; return Promise.reject(new DOMException('', 'NotAllowedError')) }
    if (this.paused) { this.paused = false; this.fire('play'); this.fire('playing') }
    return Promise.resolve()
  })
  pause = vi.fn(() => { if (!this.paused) { this.paused = true; this.fire('pause') } })
  fire(type: string) { this.dispatchEvent(new Event(type)) }
  /** Plays on by `seconds`, a timeupdate every 250 ms. */
  advance(seconds: number) {
    for (let t = 0; t < seconds; t += 0.25) { this.currentTime += 0.25; vi.advanceTimersByTime(250); this.fire('timeupdate') }
  }
  seekTo(t: number) { this.seeking = true; this.currentTime = t; this.fire('seeking'); this.seeking = false; this.fire('timeupdate'); this.fire('seeked') }
}

let vid: FakeVideo & { listeners: number }
let saves: [number, number][]
let notes: string[]
let controller: PlayerController
let fetch: ReturnType<typeof vi.fn<PlayerOptions['fetch']>>
const answer = (url: string, o: object = {}) => ({ url, mode: 'remux', file_id: 'f1', tracks: { audio: 1 }, next_episode: null, next_missing: null, segments: [], ...o }) as unknown as Awaited<ReturnType<PlayerOptions['fetch']>>
const make = (o: Partial<PlayerOptions> = {}) => {
  controller = new PlayerController({ startMs: 0, fetch, kindOf: async () => 'episode', notify: (t) => notes.push(t), save: (p, d) => saves.push([p, d]), ...o })
  controller.start(vid as unknown as HTMLVideoElement)
  return controller
}
const playing = () => { make(); void controller.play('user') }
const flush = () => vi.advanceTimersByTimeAsync(0)
/** The first stream is in. */
const loaded = async (o: Partial<PlayerOptions> = {}) => { make(o); controller.begin({}); await flush() }
const NEXT = { id: 'e5', series_id: 's1', season_id: 'z1', season_number: 1, number: 5, title: 'Five' }
const MISSING = { id: 'e4', season_number: 1, number: 4, title: 'Four' }
/** Where each stream was told to begin, in seconds. */
const starts = () => vi.mocked(attachPlayback).mock.calls.map(([, , at]) => at)
const streams = () => vi.mocked(attachPlayback).mock.calls.map(([, src]) => src)

beforeEach(() => {
  vi.useFakeTimers()
  vid = count(new FakeVideo())
  saves = []
  notes = []
  fetch = vi.fn(async () => answer('/a.m3u8'))
  vi.mocked(attachPlayback).mockReset().mockImplementation(() => () => {})
})
afterEach(() => {
  controller?.dispose()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('progress', () => {

  it('a seek is not played time, and the count starts again after each save', () => {
    playing()
    vid.advance(6)
    vid.seekTo(200) // the jump does not count
    vi.advanceTimersByTime(400)
    expect(saves).toEqual([[200_000, 600_000]])
    vid.advance(9.75)
    expect(saves).toHaveLength(1)
    vid.advance(0.25)
    expect(saves).toEqual([[200_000, 600_000], [210_000, 600_000]])
  })

  it('saves on pause, once after a burst of seeks, on hide and on pagehide', () => {
    playing()
    vid.currentTime = 30
    vid.pause()
    expect(saves).toEqual([[30_000, 600_000]])
    vid.seekTo(40)
    vi.advanceTimersByTime(200)
    vid.seekTo(50)
    vi.advanceTimersByTime(399)
    expect(saves).toHaveLength(1)
    vi.advanceTimersByTime(1)
    expect(saves).toEqual([[30_000, 600_000], [50_000, 600_000]])
    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible')
    document.dispatchEvent(new Event('visibilitychange'))
    expect(saves).toHaveLength(2)
    visibility.mockReturnValue('hidden')
    document.dispatchEvent(new Event('visibilitychange'))
    expect(saves).toHaveLength(3)
    window.dispatchEvent(new Event('pagehide'))
    expect(saves).toHaveLength(4)
  })
})

describe('skip segments', () => {
  const seg = (kind: string, start_ms: number, end_ms: number | null, final = false) => ({ kind, start_ms, end_ms, final })
  /** A file of 600 s with these segments, playing outside a room. */
  const playingWith = async (segments: object[], o: object = {}) => {
    fetch.mockResolvedValue(answer('/a.m3u8', { segments, ...o }))
    make()
    controller.configure({ saving: true, reportFailure: undefined, upNext: true })
    controller.begin({})
    await flush()
    vid.fire('loadedmetadata')
    vid.fire('loadeddata')
    void controller.play('user')
  }
  const at = (seconds: number) => { vid.seekTo(seconds) }

  it('skips a credits block to the scene after it, not to the end of the file', async () => {
    await playingWith([seg('credits', 400_000, 450_000), seg('post_credits', 450_000, 480_000), seg('credits', 480_000, null, true)])
    at(410)
    controller.skipSegment()
    expect(vid.currentTime).toBe(450)
    expect(controller.snapshot().segment).toBeNull()
  })

  it('keeps a declined Up Next through pause and play in the final credits, and offers it again after leaving the block', async () => {
    await playingWith([seg('credits', 560_000, null, true)], { next_episode: NEXT })
    at(570)
    controller.declineNext()
    vid.pause()
    void controller.play('user')
    expect(controller.snapshot().phase).toBe('playing')
    at(580)
    expect(controller.snapshot().phase).toBe('playing')
    at(300) // back into the episode
    expect(controller.snapshot().phase).toBe('playing')
    at(565)
    expect(controller.snapshot().phase).toBe('upnext')
  })

  it('keeps the no when the credits run out at the end, and offers again after playing from the end', async () => {
    await playingWith([seg('credits', 560_000, null, true)], { next_episode: NEXT })
    at(570)
    controller.declineNext()
    vid.currentTime = 600
    vid.fire('timeupdate')
    vid.fire('ended')
    expect(controller.snapshot().phase).toBe('ended')
    vid.pause()
    vid.currentTime = 0
    void controller.play('user')
    at(570)
    expect(controller.snapshot().phase).toBe('upnext')
  })

  it('keeps the "not in your library" note for the end', async () => {
    await playingWith([seg('credits', 560_000, null, true)], { next_missing: MISSING })
    at(570)
    expect(controller.snapshot().phase).toBe('playing')
    vid.fire('ended')
    expect(controller.snapshot().phase).toBe('missing')
  })
})

describe('the stream', () => {

  it('a new quality is a new stream that goes on where the old one was, and plays only if it played', async () => {
    await loaded()
    void controller.play('user')
    vid.fire('loadedmetadata')
    vid.currentTime = 42
    fetch.mockResolvedValue(answer('/b.m3u8', { mode: 'transcode' }))
    controller.setQuality('720p')
    await flush()
    expect(fetch).toHaveBeenLastCalledWith({ quality: '720p', subtitle: undefined, audio: undefined, fileId: 'f1' })
    expect(streams()).toEqual(['/a.m3u8', '/b.m3u8'])
    vid.currentTime = 0
    vid.paused = true
    vid.fire('loadedmetadata')
    expect(vid.currentTime).toBe(42)
    expect(vid.play).toHaveBeenCalledTimes(2)
    fetch.mockResolvedValue(answer('/c.m3u8', { mode: 'transcode' }))
    controller.setQuality('480p')
    await flush()
    controller.pauseLoading()
    vid.fire('loadedmetadata')
    expect(vid.play).toHaveBeenCalledTimes(2)
  })

  it('each stream loads from where it begins: the saved position, then where the one before was', async () => {
    vid.duration = 3600
    await loaded({ startMs: 900_000 })
    expect(starts()).toEqual([900])
    fetch.mockResolvedValue(answer('/b.m3u8', { mode: 'transcode' }))
    controller.setQuality('720p') // before the metadata: the stream has no position yet
    await flush()
    expect(starts()).toEqual([900, 900])
    vid.fire('loadedmetadata')
    expect(vid.currentTime).toBe(900)
    vid.currentTime = 1200
    controller.setQuality('480p')
    await flush()
    expect(starts()).toEqual([900, 900, 1200])
  })

  it('ends the session of a stream it replaces, of one it does not load, and its own when it closes', async () => {
    const stopped: string[] = []
    fetch.mockResolvedValue(answer('/a.m3u8', { session_id: 's1' }))
    await loaded({ stop: (id) => stopped.push(id) })
    expect(stopped).toEqual([])
    fetch.mockResolvedValue(answer('/b.m3u8', { mode: 'transcode', session_id: 's2' }))
    controller.setQuality('720p')
    await flush()
    expect(stopped).toEqual(['s1'])
    fetch.mockResolvedValue(answer('/b2.m3u8', { mode: 'transcode', session_id: 's3', tracks: { audio: 1, subtitle: 3 } }))
    controller.setSubtitle({ track: 3, fileId: 'f1' }, 3) // a text subtitle: the loaded stream stays
    await flush()
    expect(streams()).toEqual(['/a.m3u8', '/b.m3u8'])
    expect(stopped).toEqual(['s1', 's3'])
    controller.dispose()
    expect(stopped).toEqual(['s1', 's3', 's2'])
  })

  it('a text subtitle swaps the subtitle and keeps the stream; a burned-in one is a new stream', async () => {
    await loaded()
    fetch.mockResolvedValue(answer('/a2.m3u8', { tracks: { audio: 1, subtitle: 3 }, subtitle: { format: 'vtt', segments: { playlist_url: '/s.m3u8', segment_url: '/s/{index}.vtt', lookback_ms: 0 } } }))
    controller.setSubtitle({ track: 2, fileId: 'f1' }, 2)
    await flush()
    expect(streams()).toEqual(['/a.m3u8'])
    expect(controller.snapshot()).toMatchObject({ activeSub: 3, subtitle: { format: 'vtt' } })
    expect(notes).toEqual(['The server chose another subtitle track'])
    fetch.mockResolvedValue(answer('/burn.m3u8', { mode: 'transcode', tracks: { audio: 1 } }))
    controller.setSubtitle({ burn: 4, fileId: 'f1' })
    await flush()
    expect(streams()).toEqual(['/a.m3u8', '/burn.m3u8'])
    expect(controller.snapshot()).toMatchObject({ activeSub: 4, subtitle: null })
  })

  it('the first request names no file and moss picks; from its answer on, every request names the file that plays', async () => {
    fetch.mockResolvedValue(answer('/a.m3u8', { file_id: 'f2' }))
    await loaded()
    expect(fetch.mock.calls[0]![0].fileId).toBeUndefined()
    expect(controller.snapshot().choice.fileId).toBe('f2')
    expect(controller.snapshot().stream?.fileId).toBe('f2')
    fetch.mockResolvedValue(answer('/b.m3u8', { mode: 'transcode', file_id: 'f2' }))
    controller.setQuality('720p')
    await flush()
    expect(fetch).toHaveBeenLastCalledWith({ quality: '720p', subtitle: undefined, audio: undefined, fileId: 'f2' })
    expect(fetch).toHaveBeenCalledTimes(2) // naming the file is not a new stream
  })

  it('a track pick before the first answer names its file; a pick of another file leaves the request', async () => {
    make()
    controller.setSubtitle({ track: 3, fileId: 'f2' })
    controller.begin({ audio: { track: 2, fileId: 'f1' } })
    await flush()
    expect(fetch).toHaveBeenLastCalledWith({ quality: 'auto', subtitle: { track: 3, fileId: 'f2' }, audio: undefined, fileId: 'f2' })
  })

  it('another file is a new stream, and the track picks of the old file go', async () => {
    await loaded()
    fetch.mockResolvedValue(answer('/a2.m3u8', { tracks: { audio: 2 } }))
    controller.setAudio({ track: 2, fileId: 'f1' })
    await flush()
    fetch.mockResolvedValue(answer('/b.m3u8', { file_id: 'f2' }))
    controller.setFile('f2', { subtitle: { off: true } })
    await flush()
    expect(fetch).toHaveBeenLastCalledWith({ quality: 'auto', subtitle: { off: true }, audio: undefined, fileId: 'f2' })
    expect(streams()).toEqual(['/a.m3u8', '/a2.m3u8', '/b.m3u8'])
    expect(controller.snapshot().stream?.fileId).toBe('f2')
  })

  it('a change that fails or that the server cannot make keeps the stream and the old choice', async () => {
    await loaded()
    controller.setQuality('720p') // the server plays only the file as it is
    await flush()
    expect(controller.snapshot().choice.quality).toBe('auto')
    fetch.mockRejectedValue(new Error('down'))
    controller.setAudio({ track: 2, fileId: 'f1' })
    await flush()
    expect(controller.snapshot().choice.audio).toBeUndefined()
    expect(streams()).toEqual(['/a.m3u8'])
    expect(notes).toEqual(["This server can't change the quality", "Couldn't change the audio"])
  })

  it.each<[string, () => void]>([
    ['quality', () => controller.setQuality('480p')],
    ['audio', () => controller.setAudio({ track: 2, fileId: 'f1' })],
    ['subtitles', () => controller.setSubtitle({ track: 3, fileId: 'f1' })],
  ])('a change of %s that a busy server refuses says so, and the picture goes on as it was', async (_, change) => {
    const stopped: string[] = []
    await loaded({ stop: (id) => { stopped.push(id) } })
    const before = controller.snapshot()
    fetch.mockRejectedValue(new ApiError(503, 'transcode_busy', 'the server converts as many videos as it may', { retry_after_s: 5 }))
    change()
    await flush()
    expect(notes).toEqual(['The server is busy with other videos. Try again in a few minutes.'])
    expect(streams()).toEqual(['/a.m3u8'])
    expect(stopped).toEqual([])
    expect(controller.snapshot()).toMatchObject({ choice: before.choice, stream: before.stream, failed: undefined, preparing: false })
  })

  it('a saved quality starts the first stream at that preset; a server that plays the file as it is shows Original', async () => {
    fetch.mockResolvedValueOnce(answer('/a.m3u8', { mode: 'transcode' }))
    make()
    controller.begin({ quality: '720p' })
    await flush()
    expect(fetch).toHaveBeenLastCalledWith({ quality: '720p', subtitle: undefined, audio: undefined, fileId: undefined })
    expect(controller.snapshot().choice.quality).toBe('720p')
    controller.dispose()
    make()
    controller.begin({ quality: '720p' })
    await flush()
    expect(controller.snapshot().choice.quality).toBe('original')
    expect(fetch).toHaveBeenCalledTimes(2) // no second request for Original
  })

  describe('a conversion that stops to buffer', () => {
    const converted = (url: string) => answer(url, { mode: 'transcode', processing: { video: 'transcode', audio: 'transcode' } })
    /** Plays 4 seconds, then the picture runs out for a moment. */
    const stall = () => { vid.advance(4); vid.fire('waiting'); vid.fire('playing') }
    const converting = async (first = converted('/a.m3u8')) => {
      fetch.mockResolvedValue(first)
      await loaded()
      vid.fire('loadedmetadata')
      vid.fire('loadeddata')
      void controller.play('user')
      fetch.mockResolvedValue(converted('/b.m3u8'))
    }
    const below = () => fetch.mock.calls.map(([c]) => c.below)

    it('goes lower at the second stop, stays there, and goes on at the same place', async () => {
      await converting()
      stall()
      await flush()
      expect(below()).toEqual([undefined])
      stall()
      await flush()
      expect(below()).toEqual([undefined, 2160])
      expect(streams()).toEqual(['/a.m3u8', '/b.m3u8'])
      expect(starts().at(-1)).toBe(8)
      vid.videoHeight = 1080
      vid.fire('loadedmetadata')
      vid.advance(300)
      controller.setAudio({ track: 1, fileId: 'f1' })
      await flush()
      expect(below()).toEqual([undefined, 2160, 2160])
      // Another pick is the viewer's, and moss chooses again.
      controller.setQuality('original')
      await flush()
      expect(below().at(-1)).toBeUndefined()
      expect(notes).toEqual([])
    })

    it.each<[string, () => Promise<void>, () => void]>([
      ['a stop now and then', () => converting(), () => { stall(); vid.advance(61); stall() }],
      ['a seek, which fills the buffer first', () => converting(), () => { for (const t of [50, 90, 130]) { vid.seekTo(t); vid.fire('waiting'); vid.fire('playing') } }],
      ['the lowest height', () => converting(), () => { vid.videoHeight = 480; stall(); stall() }],
      ['a file sent as it is', () => converting(answer('/a.m3u8')), () => { stall(); stall(); stall() }],
    ])('keeps the stream after %s', async (_, open, happens) => {
      await open()
      happens()
      await flush()
      expect(fetch).toHaveBeenCalledTimes(1)
    })

    it('keeps the quality that the viewer picked', async () => {
      await converting()
      controller.setQuality('original')
      await flush()
      vid.fire('loadedmetadata')
      stall()
      stall()
      await flush()
      expect(fetch).toHaveBeenCalledTimes(2)
    })

    it('says nothing when the server refuses the lower one: the picture goes on', async () => {
      await converting()
      fetch.mockRejectedValue(new ApiError(503, 'transcode_busy', 'busy'))
      stall()
      stall()
      await flush()
      expect(notes).toEqual([])
      expect(streams()).toEqual(['/a.m3u8'])
      expect(controller.snapshot()).toMatchObject({ choice: { quality: 'auto' }, failed: undefined })
    })

    it('says so when the server refuses a pick of the viewer that came while the lower one was asked for', async () => {
      await converting()
      fetch.mockReturnValueOnce(new Promise(() => {})) // the lower one: no answer yet
      stall()
      stall()
      fetch.mockRejectedValue(new Error('down'))
      controller.setAudio({ track: 2, fileId: 'f1' })
      await flush()
      expect(below()).toEqual([undefined, 2160, 2160])
      expect(notes).toEqual(["Couldn't change the audio"])
    })

    it('in a room, is lower for this member alone: the room gets no command, and is told that this player loads again', async () => {
      const sent: string[] = []
      const clock = new Clock(() => Date.now())
      for (let i = 0; i < 5; i++) clock.sample(1000, 1000, 1000, 1000)
      const driver = new Driver({ send: (m) => { sent.push(m.t); return true }, refreshClock: () => {} }, clock)
      driver.warmUp = false
      vid.buffered = { length: 1, start: () => 0, end: () => 600 }
      fetch.mockResolvedValue(converted('/a.m3u8'))
      make()
      controller.configure({ saving: true, reportFailure: undefined, upNext: false, room: 'r1' })
      const leave = controller.attachSync(driver)
      controller.begin({})
      await flush()
      vid.fire('loadedmetadata')
      vid.fire('loadeddata')
      driver.handle({ t: 'members', members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2' })] })
      driver.handle({ t: 'welcome', member_id: 'u1:d1', user_id: 'u1', server_now: Date.now(), room: makeRoom({ item_id: 'm1', phase: 'playing', position_ms: 0, anchor: Date.now() }) })
      await vi.advanceTimersByTimeAsync(1000)
      expect(vid.paused).toBe(false)
      sent.length = 0
      // As a browser does: a new source empties the element, which pauses it.
      vi.mocked(attachPlayback).mockImplementation(() => { vid.paused = true; vid.fire('emptied'); vid.fire('pause'); vid.fire('loadstart'); return () => {} })
      fetch.mockResolvedValue(converted('/b.m3u8'))
      stall()
      stall()
      await flush()
      vid.fire('loadedmetadata')
      vid.fire('loadeddata')
      vid.fire('canplay')
      await vi.advanceTimersByTimeAsync(1000)
      expect(fetch).toHaveBeenLastCalledWith(expect.objectContaining({ below: 2160, room: 'r1' }))
      expect(streams()).toEqual(['/a.m3u8', '/b.m3u8'])
      expect(sent).toContain('restarting')
      expect(sent.filter((t) => ['play', 'pause', 'seek', 'set_item', 'settings'].includes(t))).toEqual([])
      leave()
      driver.dispose()
    })
  })

  it('a volume change is in the state at once, before the element tells', () => {
    make()
    controller.setVolume(0.35)
    expect(controller.snapshot().volume).toBe(0.35)
    controller.setVolume(2)
    expect(controller.snapshot().volume).toBe(1)
  })

  it('a file moss declines as it is plays converted, and Original is no longer offered', async () => {
    fetch.mockRejectedValueOnce(new ApiError(400, 'cannot_play', 'no'))
    await loaded()
    expect(fetch.mock.calls.map(([c]) => c.quality)).toEqual(['auto', '1080p'])
    expect(controller.snapshot()).toMatchObject({ noOriginal: true, choice: { quality: '1080p' } })
    expect(streams()).toEqual(['/a.m3u8'])
  })

  it('a failure to start says why, tells the room, and Retry asks again', async () => {
    const report = vi.fn()
    fetch.mockRejectedValueOnce(new ApiError(503, 'source_unavailable', 'gone', { reason: 'engine_stopped' }))
    make()
    controller.configure({ saving: true, reportFailure: report, upNext: false })
    controller.begin({})
    await flush()
    const text = "The download engine that streams this episode isn't running. Try again after kownip restarts."
    expect(controller.snapshot().failed).toEqual({ message: text })
    expect(report).toHaveBeenCalledWith(text)
    controller.retry()
    expect(controller.snapshot()).toMatchObject({ failed: undefined, waiting: true })
    await flush()
    expect(streams()).toEqual(['/a.m3u8'])
    vid.error = { code: 4, message: '' } as MediaError
    vid.fire('error')
    expect(controller.snapshot().failed?.message).toMatch(/could not use this stream/)
  })

  it('an answer that cannot be used is a failure to start', async () => {
    fetch.mockResolvedValueOnce({ id: 'u2' } as never)
    make()
    controller.begin({})
    await flush()
    expect(controller.snapshot().failed).toEqual({ message: "The player can't use the answer of the server. Reload the page and try again.", retry: false })
  })

  it('reports invalid_stream_layout with its error code in technical details', async () => {
    fetch.mockRejectedValueOnce(new ApiError(422, 'invalid_stream_layout', 'bad layout'))
    make()
    controller.begin({})
    await flush()
    expect(controller.snapshot().failed).toEqual({
      message: "This file's download data can't be read, so it can't be played. Grab it again to play.",
      details: 'invalid_stream_layout',
      retry: false,
    })
  })

  describe('the page goes away', () => {
    const leave = (type: string, persisted: boolean) => window.dispatchEvent(Object.assign(new Event(type), { persisted }))
    const setup = async () => {
      const calls: string[] = []
      let n = 0
      fetch.mockImplementation(async () => answer(`/${++n}.m3u8`, { session_id: `s${n}` }))
      await loaded({ save: (p) => { calls.push(`save ${p}`) }, stop: (id) => { calls.push(`stop ${id}`) } })
      vid.fire('loadedmetadata')
      void controller.play('user')
      vid.currentTime = 90
      return calls
    }

    it('its session ends once, after the last position is saved', async () => {
      const calls = await setup()
      leave('pagehide', false)
      expect(calls).toEqual(['save 90000', 'stop s1'])
      controller.dispose()
      expect(calls).toEqual(['save 90000', 'stop s1'])
    })

    it('a hidden page keeps its session: the sound goes on in the background', async () => {
      const calls = await setup()
      const hidden = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
      document.dispatchEvent(new Event('visibilitychange'))
      expect(calls).toEqual(['save 90000'])
      hidden.mockRestore()
    })

    it('back from the browser cache it asks for a new stream, at the same position and playing', async () => {
      const calls = await setup()
      leave('pagehide', true)
      vid.pause() // the browser stops the picture of a cached page
      expect(streams()).toEqual(['/1.m3u8'])
      leave('pageshow', true)
      await flush()
      expect(streams()).toEqual(['/1.m3u8', '/2.m3u8'])
      vid.currentTime = 0 // the new stream begins
      vid.fire('loadedmetadata')
      expect(vid.currentTime).toBe(90)
      expect(vid.paused).toBe(false)
      controller.dispose()
      expect(calls.filter((c) => c.startsWith('stop'))).toEqual(['stop s1', 'stop s2'])
    })

    it('the first show of a page is not a return', async () => {
      await setup()
      leave('pageshow', false)
      await flush()
      expect(streams()).toEqual(['/1.m3u8'])
    })
  })

  it('a stream that breaks because the title was removed says so, and a network problem stays one', async () => {
    const gone = vi.fn(async () => false)
    await loaded({ gone })
    vid.error = { code: 2, message: '' } as MediaError
    vid.fire('error')
    await flush()
    expect(controller.snapshot().failed?.message).toMatch(/network problem/)
    gone.mockResolvedValue(true)
    vid.fire('error')
    await flush()
    expect(controller.snapshot().failed).toEqual(UNAVAILABLE)
  })

  describe('the server is away', () => {
    const AWAY = { message: 'network', away: 'silent' } as const
    let up: boolean
    let asked: number
    const back = () => { asked++; return up ? Promise.resolve() : Promise.reject(new NetworkError('x')) }
    const breaks = (failed: Parameters<Parameters<typeof attachPlayback>[3]>[0]) => vi.mocked(attachPlayback).mock.calls.at(-1)![3](failed)
    const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms)
    beforeEach(() => {
      up = false
      asked = 0
      let n = 0
      fetch.mockImplementation(async () => { if (!up) throw new NetworkError('x'); return answer(`/${++n}.m3u8`, { session_id: `s${n}`, resume_position_ms: 5000 }) })
    })
    const plays = async (o: Partial<PlayerOptions> = {}) => {
      up = true
      await loaded({ startMs: undefined, back, ...o })
      vid.fire('loadedmetadata')
      vid.fire('loadeddata')
      void controller.play('user')
      vid.currentTime = 90
      up = false
    }

    it('a stream that lost the server goes on by itself when the server is back, at its place and playing', async () => {
      await plays()
      breaks(AWAY)
      await wait(20_000)
      expect(controller.snapshot().failed).toEqual(AWAY)
      expect(streams()).toEqual(['/1.m3u8'])
      expect(asked).toBeGreaterThan(5)
      up = true
      await wait(2500)
      expect(controller.snapshot().failed).toBeUndefined()
      expect(streams()).toEqual(['/1.m3u8', '/2.m3u8'])
      expect(starts().at(-1)).toBe(90)
      vid.pause()
      vid.currentTime = 0
      vid.fire('loadedmetadata')
      expect(vid.currentTime).toBe(90)
      expect(vid.paused).toBe(false)
      const before = asked
      await wait(20_000)
      expect(asked).toBe(before)
    })

    it('a paused stream comes back paused', async () => {
      await plays()
      vid.pause()
      breaks(AWAY)
      up = true
      await wait(2500)
      vid.currentTime = 0
      vid.fire('loadedmetadata')
      expect(vid.currentTime).toBe(90)
      expect(vid.paused).toBe(true)
    })

    it('Retry keeps the place too', async () => {
      await plays()
      breaks({ message: 'broken' })
      up = true
      controller.retry()
      await flush()
      expect(starts().at(-1)).toBe(90)
    })

    it('a first stream that found no server starts by itself', async () => {
      await loaded({ back })
      expect(controller.snapshot().failed?.message).toMatch(/can't be reached/)
      up = true
      await wait(2500)
      expect(streams()).toEqual(['/1.m3u8'])
      expect(controller.snapshot().failed).toBeUndefined()
    })

    it('a server that goes away again is waited for again', async () => {
      await plays()
      breaks(AWAY)
      up = true
      await wait(2500)
      up = false
      breaks(AWAY)
      await wait(10_000)
      up = true
      await wait(2500)
      expect(streams()).toHaveLength(3)
    })

    it('a session that the server does not know any more is replaced once', async () => {
      await plays()
      up = true
      breaks({ message: 'gone', away: 'forgotten' })
      await wait(2500)
      expect(streams()).toHaveLength(2)
      breaks({ message: 'gone', away: 'forgotten' })
      await wait(20_000)
      expect(streams()).toHaveLength(2)
      expect(controller.snapshot().failed?.message).toBe('gone')
    })

    it('any other failure waits for the person', async () => {
      await plays()
      up = true
      breaks({ message: 'broken' })
      await wait(20_000)
      expect(asked).toBe(0)
      expect(streams()).toHaveLength(1)
    })

    it('nothing is asked for after the player closed', async () => {
      await plays()
      breaks(AWAY)
      controller.dispose()
      await wait(20_000)
      expect(asked).toBe(0)
    })

    it('in a room the room says where the stream goes on', async () => {
      await plays()
      controller.attachSync({ attach: () => {}, release: () => undefined, startsAt: () => 64, userPlay: async () => {}, userPause: () => {}, userSeek: () => {}, userSkip: () => 0 })
      breaks(AWAY)
      up = true
      await wait(2500)
      expect(starts().at(-1)).toBe(64)
    })
  })

  it("a member with only the room's pass asks with the room, and its broken stream is not called removed", async () => {
    const gone = vi.fn(async () => true) // moss answers 404 for the title itself
    make({ gone })
    controller.configure({ saving: false, reportFailure: undefined, upNext: false, room: 'r1' })
    controller.begin({})
    await flush()
    expect(fetch).toHaveBeenCalledWith(expect.objectContaining({ room: 'r1' }))
    vid.error = { code: 2, message: '' } as MediaError
    vid.fire('error')
    await flush()
    expect(gone).not.toHaveBeenCalled()
    expect(controller.snapshot().failed?.message).toMatch(/network problem/)
  })

  it('the end of the hold plays only a picture that played before it, muted when the browser refuses the sound', async () => {
    make()
    controller.hold()
    expect(controller.resumes).toBe(false) // paused when the hold began
    playing()
    controller.hold()
    expect(vid.paused).toBe(true)
    expect(controller.resumes).toBe(true)
    vid.playRejects = 1
    controller.resume(() => {})
    await vi.advanceTimersByTimeAsync(0)
    expect(controller.snapshot().muted).toBe(true)
    expect(vid.muted).toBe(true)
    expect(vid.paused).toBe(false)
  })
})

describe('the saved place', () => {
  const inRoom = () => {
    make()
    controller.attachSync({ attach: () => {}, release: () => false, startsAt: () => undefined, userPlay: async () => {}, userPause: () => {}, userSeek: () => {}, userSkip: () => 0 })
  }
  /** The room plays the element for a moment and puts it back. */
  const warmUp = () => { void vid.play(); vid.advance(0.5); vid.pause(); vid.seekTo(0); vi.advanceTimersByTime(1000) }

  it('stays until something was watched in a room: the moves of its start (a warm-up, the seeks) save nothing', () => {
    inRoom()
    warmUp()
    document.dispatchEvent(new Event('visibilitychange'))
    window.dispatchEvent(new Event('pagehide'))
    expect(saves).toEqual([])
    void vid.play()
    vid.advance(3)
    vid.pause()
    expect(saves).toEqual([[3000, 600_000]])
  })

  it('stays when the viewer leaves the room before anything was watched', () => {
    make()
    const leave = controller.attachSync({ attach: () => {}, release: () => false, startsAt: () => undefined, userPlay: async () => {}, userPause: () => {}, userSeek: () => {}, userSkip: () => 0 })
    warmUp()
    leave()
    vid.seekTo(0)
    vi.advanceTimersByTime(1000)
    controller.save()
    expect(saves).toEqual([])
  })

  it("is the viewer's again after their own seek, also one to the start", () => {
    inRoom()
    warmUp()
    controller.seek(0, 'user')
    vid.seekTo(0)
    vi.advanceTimersByTime(1000)
    expect(saves).toEqual([[0, 600_000]])
  })
})

describe('where the first stream starts', () => {
  const saved = async () => answer('/a.m3u8', { resume_position_ms: 240_000 })
  const inRoom = (at: number | undefined) => ({ attach: () => {}, release: () => undefined, startsAt: () => at, userPlay: async () => {}, userPause: () => {}, userSeek: () => {}, userSkip: () => 0 })
  /** The room has the element before the answer comes, as in the app. */
  const opened = async (o: Partial<PlayerOptions>, sync?: ReturnType<typeof inRoom>) => {
    make({ fetch: saved, ...o })
    if (sync) controller.attachSync(sync)
    controller.begin({})
    await flush()
    return starts()
  }

  it('at the saved place when the page asked for none, and at 0 when it asked for 0', async () => {
    expect(await opened({ startMs: undefined })).toEqual([240])
    vi.mocked(attachPlayback).mockClear()
    expect(await opened({ startMs: 0 })).toEqual([0])
  })

  it('at the position of the room, before the places of the person', async () => {
    expect(await opened({ startMs: 0 }, inRoom(1800))).toEqual([1800])
  })

  it.each([
    ['the saved place', 240_000, 99_999_999_999, 240],
    ['the start, when nothing is saved', null, 99_999_999_999, 0],
    ['the start, when the saved place is past the end too', 900_000, 99_999_999_999, 0],
    ['the start, when the saved place is past the end of a new file', 900_000, undefined, 0],
    ['the saved place, for a place at the last second', 240_000, 599_500, 240],
  ])('a place the title does not have: at %s, and nothing is saved', async (_, resume, startMs, at) => {
    make({ startMs, fetch: async () => answer('/a.m3u8', { resume_position_ms: resume }) })
    controller.begin({})
    await flush()
    vid.currentTime = 599.9 // where HLS.js goes for a place past the end
    vid.fire('loadedmetadata')
    expect(vid.currentTime).toBe(at)
    vid.fire('seeked')
    vi.advanceTimersByTime(2000)
    expect(saves.filter(([position]) => position === 0 || position > 590_000)).toEqual([])
  })

  it('where the person was, while the room has no position yet', async () => {
    expect(await opened({ startMs: 95_000 }, inRoom(undefined))).toEqual([95])
  })
})

describe('a room', () => {
  const room = () => ({ attach: vi.fn(), release: vi.fn(() => undefined), startsAt: () => undefined, userPlay: vi.fn(async () => {}), userPause: vi.fn(), userSeek: vi.fn(), userSkip: vi.fn(() => 70) })

  it("sends the viewer's commands to the room first, and drops the player's own", async () => {
    make()
    const sync = room()
    controller.attachSync(sync)
    expect(sync.attach.mock.calls[0]![0]()).toBe(vid)
    await controller.play('user')
    controller.pause('user')
    controller.seek(30, 'user')
    controller.skip(10)
    expect([sync.userPlay, sync.userPause, sync.userSeek, sync.userSkip].map((f) => f.mock.calls)).toEqual([[[]], [[]], [[30]], [[10]]])
    expect(controller.timeline().time).toBe(70)
    await expect(controller.play('auto')).resolves.toBeUndefined()
    controller.pause('auto')
    controller.seek(5, 'auto')
    expect(vid.play).not.toHaveBeenCalled()
    expect(vid.pause).not.toHaveBeenCalled()
    expect(vid.currentTime).toBe(0)
  })

  describe('the session', () => {
    const link = (session: string) => answer('/video/t/hls/file-1/master.m3u8', { session_id: session })
    let report: ReturnType<typeof vi.fn<NonNullable<PlayerOptions['report']>>>
    let stop: ReturnType<typeof vi.fn<NonNullable<PlayerOptions['stop']>>>
    beforeEach(() => {
      report = vi.fn(async () => {})
      stop = vi.fn(async () => {})
      fetch.mockResolvedValue(link('s1'))
    })

    it('reports a media error once, with the session and the error', async () => {
      await loaded({ report, stop })
      vid.error = { code: 3, message: 'decode' } as MediaError
      vid.fire('error')
      vid.fire('error')
      expect(report).toHaveBeenCalledTimes(1)
      expect(report).toHaveBeenCalledWith('s1', { first_frame: false, error: { code: 'Media error 3: decode', message: expect.stringMatching(/could not decode/) } })
    })

    it('reports a failure of the engine, and says first_frame when a picture showed', async () => {
      await loaded({ report, stop })
      vid.fire('playing')
      vi.mocked(attachPlayback).mock.calls[0]![3]({ message: 'Network', details: 'HLS.js: networkError (manifestLoadError)' })
      expect(report).toHaveBeenCalledWith('s1', { first_frame: true, error: { code: 'HLS.js: networkError (manifestLoadError)', message: 'Network' } })
    })

    it('reports again for a new session after Retry', async () => {
      await loaded({ report, stop })
      vid.fire('error')
      fetch.mockResolvedValue(link('s2'))
      controller.retry()
      await flush()
      vid.fire('error')
      expect(report.mock.calls.map(([s]) => s)).toEqual(['s1', 's2'])
    })

    it('sends nothing without a session, and a failing report changes nothing', async () => {
      fetch.mockResolvedValue(answer('/a.m3u8', { session_id: '' }))
      await loaded({ report, stop })
      vid.fire('error')
      expect(report).not.toHaveBeenCalled()
      controller.dispose()
      fetch.mockResolvedValue(link('s3'))
      report.mockImplementation(() => { throw new Error('sync') })
      await loaded({ report, stop })
      vid.fire('error')
      expect(report).toHaveBeenCalledTimes(1)
      expect(controller.snapshot().failed).toBeDefined()
    })

    it('stops the session when the player is disposed, once', async () => {
      await loaded({ report, stop })
      controller.dispose()
      controller.dispose()
      expect(stop).toHaveBeenCalledTimes(1)
      expect(stop).toHaveBeenCalledWith('s1')
    })

    it('sends nothing for an answer with an empty session id', async () => {
      fetch.mockResolvedValue(link(''))
      await loaded({ report, stop })
      vid.fire('error')
      controller.dispose()
      expect(report).not.toHaveBeenCalled()
      expect(stop).not.toHaveBeenCalled()
    })

    it('ends the session of an answer that comes after the player closed, or after a newer pick', async () => {
      const answers: ((v: Awaited<ReturnType<PlayerOptions['fetch']>>) => void)[] = []
      fetch.mockImplementation(() => new Promise((r) => { answers.push(r) }))
      await loaded({ report, stop })
      controller.setQuality('720p')
      answers[0]!(answer('/a.m3u8', { session_id: 's1' }))
      await flush()
      expect(stop.mock.calls).toEqual([['s1']])
      controller.dispose()
      answers[1]!(answer('/b.m3u8', { session_id: 's2' }))
      await flush()
      expect(stop.mock.calls).toEqual([['s1'], ['s2']])
      expect(streams()).toEqual([])
    })

    it('a stop that fails is ignored', async () => {
      stop.mockRejectedValue(new Error('down'))
      await loaded({ report, stop })
      expect(() => controller.dispose()).not.toThrow()
      await flush()
    })
  })
})

describe('the speed', () => {
  it('stays when another stream replaces the one that plays: an element that loads takes its default rate', async () => {
    vi.mocked(attachPlayback).mockImplementation((el) => { el.playbackRate = el.defaultPlaybackRate; return () => {} })
    await loaded()
    controller.setRate(1.5)
    fetch.mockResolvedValue(answer('/b.m3u8', { mode: 'transcode' }))
    controller.setQuality('720p')
    await flush()
    expect(streams()).toHaveLength(2)
    expect(vid.playbackRate).toBe(1.5)
  })

  it('that was set before the element is there applies when it comes', () => {
    controller = new PlayerController({ fetch, kindOf: async () => 'episode', notify: () => {}, save: () => {} })
    controller.setRate(1.25)
    controller.start(vid as unknown as HTMLVideoElement)
    expect([vid.playbackRate, vid.defaultPlaybackRate]).toEqual([1.25, 1.25])
  })
})
