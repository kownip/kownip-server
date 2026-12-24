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
})
