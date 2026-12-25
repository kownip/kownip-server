import { describe, expect, it } from 'vitest'
import { stepForward, steppedMs, trackHlsOffset } from './timelineOffset'

const EVENTS = { LEVEL_LOADED: 'level', FRAG_PARSED: 'parsed' }

type Listener = Parameters<Parameters<typeof trackHlsOffset>[0]['on']>[1]

class FakeHls {
  private handlers = new Map<string, Listener[]>()
  on(event: string, cb: Listener) {
    this.handlers.set(event, [...(this.handlers.get(event) ?? []), cb])
  }
  emit(event: string, data: Parameters<Listener>[1]) {
    for (const cb of this.handlers.get(event) ?? []) cb(event, data)
  }
}

const fragments = (starts: number[]) => starts.map((start, i) => ({ level: 0, sn: i + 1, start }))
const parsed = (sn: number, video: number | undefined, extra: object = {}) => ({
  frag: { level: 0, sn, type: 'main', start: video ?? 0, elementaryStreams: { video: video === undefined ? null : { startPTS: video } }, ...extra },
})

describe('timeline offset', () => {

  it('leaves it alone for audio-only fragments, other playlists and unknown fragments', () => {
    const hls = new FakeHls()
    const offset = trackHlsOffset(hls, EVENTS)
    hls.emit('level', { details: { fragments: fragments([0, 4]) } })
    hls.emit('parsed', parsed(1, 0.08))
    hls.emit('parsed', parsed(2, undefined))
    hls.emit('parsed', parsed(2, 4.5, { type: 'audio' }))
    hls.emit('parsed', parsed(9, 40.5))
    expect(offset()).toBeCloseTo(-80)
  })
})

describe('a step to the first picture after the asked place', () => {
  it('counts while the element stays there', () => {
    const el = { currentTime: 20 }
    expect(steppedMs(el)).toBe(0)
    stepForward(el, 20.104)
    expect(el.currentTime).toBe(20.104)
    expect(steppedMs(el)).toBeCloseTo(104)
    el.currentTime = 21
    expect(steppedMs(el)).toBe(0)
  })
})
