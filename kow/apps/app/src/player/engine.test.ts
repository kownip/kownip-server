import Hls from 'hls.js'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { attachPlayback, hdrOnly } from './engine'

const master = (...ranges: (string | null)[]) => ['#EXTM3U', ...ranges.flatMap((range, i) => [
  `#EXT-X-STREAM-INF:BANDWIDTH=${i + 1}000,CODECS="hvc1.2.4.L153.90"${range ? `,VIDEO-RANGE=${range}` : ''}`,
  `index-v${i + 1}.m3u8`,
])].join('\n')

describe('hdrOnly', () => {
  it('is true when every variant is PQ or HLG', () => {
    expect(hdrOnly(master('PQ'))).toBe(true)
    expect(hdrOnly(master('PQ', 'HLG'))).toBe(true)
  })

  it('is false when a variant is SDR or names no range', () => {
    expect(hdrOnly(master('PQ', 'SDR'))).toBe(false)
    expect(hdrOnly(master('PQ', null))).toBe(false)
    expect(hdrOnly(master(null))).toBe(false)
  })

  it('is false without variants', () => {
    expect(hdrOnly('')).toBe(false)
    expect(hdrOnly('#EXTM3U\n#EXTINF:6,\nseg-1.ts')).toBe(false)
  })
})

describe('attachPlayback with HLS.js', () => {
  afterEach(() => { vi.restoreAllMocks() })

  it('loads from the position where playback begins', () => {
    vi.spyOn(Hls, 'isSupported').mockReturnValue(true)
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {})
    const loadSource = vi.spyOn(Hls.prototype, 'loadSource').mockImplementation(() => {})
    vi.spyOn(Hls.prototype, 'attachMedia').mockImplementation(() => {})
    const detach = attachPlayback(document.createElement('video'), '/hls/master.m3u8', 900, () => {})
    expect((loadSource.mock.contexts[0] as Hls).config.startPosition).toBe(900)
    detach()
  })

  it('stops at once when the server says that it cannot convert the video', () => {
    vi.spyOn(Hls, 'isSupported').mockReturnValue(true)
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {})
    const loadSource = vi.spyOn(Hls.prototype, 'loadSource').mockImplementation(() => {})
    vi.spyOn(Hls.prototype, 'attachMedia').mockImplementation(() => {})
    const stopLoad = vi.spyOn(Hls.prototype, 'stopLoad').mockImplementation(() => {})
    const failed = vi.fn()
    const detach = attachPlayback(document.createElement('video'), '/hls/master.m3u8', 0, failed)
    const hls = loadSource.mock.contexts[0] as Hls
    const answers = (reason: string | null) => {
      const request = new XMLHttpRequest()
      vi.spyOn(request, 'readyState', 'get').mockReturnValue(4)
      vi.spyOn(request, 'getResponseHeader').mockReturnValue(reason)
      hls.emit(Hls.Events.ERROR, Hls.Events.ERROR, { type: Hls.ErrorTypes.NETWORK_ERROR, details: 'fragLoadError', fatal: false, networkDetails: request } as never)
    }
    answers(null)
    expect(failed).toHaveBeenLastCalledWith(expect.objectContaining({ message: expect.stringContaining('network problem') as string }))
    answers('conversion_refused')
    expect(failed).toHaveBeenLastCalledWith(expect.objectContaining({ message: expect.stringContaining("can't convert this video") as string, retry: false }))
    expect(stopLoad).toHaveBeenCalled()
    detach()
  })
})

describe('what a lost stream says of the server', () => {
  afterEach(() => { vi.restoreAllMocks() })

  // `code`: the HTTP status of the answer, 0 for none.
  it.each<[string, object, string | undefined]>([
    ['no answer', { response: { code: 0, text: '' } }, 'silent'],
    ['no answer in time', { details: Hls.ErrorDetails.FRAG_LOAD_TIMEOUT }, 'silent'],
    ['a proxy without its server', { response: { code: 502, text: '' } }, 'silent'],
    ['a session that is gone', { response: { code: 404, text: '' } }, 'forgotten'],
    ['an error in the server', { response: { code: 500, text: '' } }, undefined],
    ['a stream that cannot be decoded', { type: Hls.ErrorTypes.MEDIA_ERROR }, undefined],
  ])('%s', (_why, data, away) => {
    vi.spyOn(Hls, 'isSupported').mockReturnValue(true)
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {})
    const loadSource = vi.spyOn(Hls.prototype, 'loadSource').mockImplementation(() => {})
    vi.spyOn(Hls.prototype, 'attachMedia').mockImplementation(() => {})
    const failed = vi.fn()
    const detach = attachPlayback(document.createElement('video'), '/hls/master.m3u8', 0, failed)
    const hls = loadSource.mock.contexts[0] as Hls
    hls.emit(Hls.Events.ERROR, Hls.Events.ERROR, { type: Hls.ErrorTypes.NETWORK_ERROR, details: Hls.ErrorDetails.FRAG_LOAD_ERROR, fatal: true, ...data } as never)
    expect((failed.mock.lastCall![0] as { away?: string }).away).toBe(away)
    detach()
  })
})

describe('a hole in front of a paused video', () => {
  afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks() })

  /** A film with open GOPs, opened at 20 s: the segment there can be shown from 20.104 s on. */
  function open(state: { paused?: boolean; seeking?: boolean; ranges?: [number, number][] } = {}) {
    vi.useFakeTimers()
    vi.spyOn(Hls, 'isSupported').mockReturnValue(true)
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {})
    const loadSource = vi.spyOn(Hls.prototype, 'loadSource').mockImplementation(() => {})
    vi.spyOn(Hls.prototype, 'attachMedia').mockImplementation(() => {})
    const flight = { state: 'IDLE', frag: { start: 19.811 } }
    vi.spyOn(Hls.prototype, 'inFlightFragments', 'get').mockImplementation(() => ({ main: flight }) as never)
    const ranges = state.ranges ?? [[20.104, 115.9]]
    const video = document.createElement('video')
    for (const [name, value] of Object.entries({ paused: state.paused ?? true, seeking: state.seeking ?? true, buffered: { length: ranges.length, start: (i: number) => ranges[i]![0], end: (i: number) => ranges[i]![1] } })) Object.defineProperty(video, name, { value })
    let at = 20
    Object.defineProperty(video, 'currentTime', { get: () => at, set: (to: number) => { at = to } })
    const detach = attachPlayback(video, '/hls/master.m3u8', 20, () => {})
    const hls = loadSource.mock.contexts[0] as Hls
    return { video, flight, detach, buffered: () => hls.emit(Hls.Events.FRAG_BUFFERED, Hls.Events.FRAG_BUFFERED, { frag: { type: 'subtitle', stats: { aborted: true }, elementaryStreams: {} } } as never) }
  }

  it('is stepped over, so that the film can start', () => {
    const { video, buffered } = open()
    buffered()
    expect(video.currentTime).toBe(20)
    vi.advanceTimersByTime(300)
    expect(video.currentTime).toBe(20.104)
  })

  it('is stepped over after a jump too, when nothing more has to load', () => {
    const { video } = open()
    video.dispatchEvent(new Event('seeking'))
    vi.advanceTimersByTime(300)
    expect(video.currentTime).toBe(20.104)
  })

  it('waits for a fragment that can fill it', () => {
    const { video, flight, buffered } = open()
    flight.state = 'FRAG_LOADING'
    buffered()
    vi.advanceTimersByTime(3000)
    expect(video.currentTime).toBe(20)
    flight.state = 'IDLE'
    vi.advanceTimersByTime(300)
    expect(video.currentTime).toBe(20.104)
  })

  it.each([
    ['a video that plays: HLS.js does it', { paused: false }],
    ['a video that has its picture', { seeking: false }],
    ['a picture that is in the buffer', { ranges: [[16, 40]] }],
    ['a buffer that is far away', { ranges: [[0, 12], [90, 120]] }],
  ] as [string, Parameters<typeof open>[0]][])('leaves %s', (_what, state) => {
    const { video, buffered } = open(state)
    buffered()
    vi.advanceTimersByTime(3000)
    expect(video.currentTime).toBe(20)
  })

  it('ends with the player', () => {
    const { video, buffered, detach } = open()
    buffered()
    detach()
    video.dispatchEvent(new Event('seeking'))
    vi.advanceTimersByTime(3000)
    expect(video.currentTime).toBe(20)
  })
})

describe('attachPlayback in Safari', () => {
  const safari = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Safari/605.1.15'

  afterEach(() => {
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
  })

  function setup(hdrDisplay: boolean, body: string) {
    vi.stubGlobal('navigator', { userAgent: safari })
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: hdrDisplay && query === '(dynamic-range: high)' }))
    const fetch = vi.fn(async () => new Response(body))
    vi.stubGlobal('fetch', fetch)
    vi.spyOn(Hls, 'isSupported').mockReturnValue(true)
    const loadSource = vi.spyOn(Hls.prototype, 'loadSource').mockImplementation(() => {})
    vi.spyOn(Hls.prototype, 'attachMedia').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    vi.spyOn(HTMLMediaElement.prototype, 'load').mockImplementation(() => {})
    const video = document.createElement('video')
    return { video, fetch, loadSource }
  }

  it('plays an HDR-only stream with HLS.js on an SDR display', async () => {
    const { video, loadSource } = setup(false, master('PQ'))
    const detach = attachPlayback(video, '/hls/master.m3u8', 0, () => {})
    await vi.waitFor(() => expect(loadSource).toHaveBeenCalledWith('/hls/master.m3u8'))
    expect(video.getAttribute('src')).toBeNull()
    detach()
  })

  it('keeps native HLS for an SDR stream', async () => {
    const { video, loadSource } = setup(false, master('SDR'))
    const detach = attachPlayback(video, '/hls/master.m3u8', 0, () => {})
    await vi.waitFor(() => expect(video.getAttribute('src')).toBe('/hls/master.m3u8'))
    expect(loadSource).not.toHaveBeenCalled()
    detach()
  })

  it('keeps native HLS on an HDR display without reading the master', () => {
    const { video, fetch } = setup(true, master('PQ'))
    const detach = attachPlayback(video, '/hls/master.m3u8', 0, () => {})
    expect(video.getAttribute('src')).toBe('/hls/master.m3u8')
    expect(fetch).not.toHaveBeenCalled()
    detach()
  })

  it('starts nothing once disposed', async () => {
    const { video, fetch, loadSource } = setup(false, master('PQ'))
    attachPlayback(video, '/hls/master.m3u8', 0, () => {})()
    await Promise.resolve()
    expect(fetch).toHaveBeenCalled()
    expect(loadSource).not.toHaveBeenCalled()
    expect(video.getAttribute('src')).toBeNull()
  })

  it('asks the server why, when native HLS is stuck', async () => {
    const { video, fetch } = setup(true, '')
    const failed = vi.fn()
    const detach = attachPlayback(video, '/hls/master.m3u8', 0, failed)
    video.dispatchEvent(new Event('stalled'))
    await vi.waitFor(() => expect(fetch).toHaveBeenCalledTimes(1))
    await Promise.resolve()
    expect(failed).not.toHaveBeenCalled()
    fetch.mockResolvedValue(new Response('', { status: 502, headers: { 'X-Kownip-Unavailable': 'conversion_refused' } }))
    video.dispatchEvent(new Event('error'))
    await vi.waitFor(() => expect(failed).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ retry: false })))
    detach()
  })
})
