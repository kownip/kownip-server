import { describe, expect, it } from 'vitest'
import { debugSections, type DebugSource } from './debugSections'
import { GB } from '../../bytes'

const track = (type: string, number: number, more: object) => ({ type, number, default: false, forced: false, ...more })
const source: DebugSource = {
  stats: { playerWidth: 1280, playerHeight: 720, videoWidth: 1920, videoHeight: 1080, bufferAhead: 12.34, frames: { dropped: 3, total: 1200 } },
  file: {
    id: 'f1', container: 'matroska', playable: true, size: 10 * GB, duration_ms: 8_000_000,
    tracks: [track('video', 1, { codec: 'hevc', width: 3840, height: 2160, hdr_format: 'hdr10' }), track('audio', 1, { codec: 'aac', channels: 2 }), track('audio', 2, { codec: 'eac3', channels: 6, language: 'en' })],
  },
  stream: { mode: 'transcode', processing: { video: 'transcode', audio: 'remux' }, protocol: 'hls', packager: 'fmp4' },
  audioNumber: 2,
  videoNote: 'Transcoding video · lower quality chosen',
  audioNote: 'Direct play',
}
const rows = (s: DebugSource) => Object.fromEntries(debugSections(s).map(({ title, rows }) => [title, Object.fromEntries(rows)]))

describe('debugSections', () => {
  it('tells the stream from the source file', () => {
    const stats = { ...source.stats, hls: { version: '1.6.0', videoCodec: 'avc1.640028', audioCodec: 'ec-3', bandwidth: 25_400_000 } }
    expect(rows({ ...source, stats })).toEqual({
      Player: { Engine: 'HLS.js 1.6.0', 'Player size': '1280 × 720', 'Dropped frames': '3 of 1200', Buffer: '12.3 s', 'Download speed': '25.4 Mbps' },
      Stream: { Format: 'HLS · fMP4', Resolution: '1920 × 1080', Video: 'H.264 · Transcoding video · lower quality chosen', Audio: 'E-AC-3 · Direct play' },
      'Source file': { Container: 'matroska', Size: '10.0 GB', 'Average bitrate': '10.7 Mbps', Resolution: '3840 × 2160', Video: 'HEVC · HDR10', Audio: 'E-AC-3 5.1 · en' },
    })
  })

  it("with the browser's own HLS, names the codec only of a track that is sent as it is", () => {
    const { Player, Stream } = rows(source)
    expect(Player).toMatchObject({ Engine: 'Browser' })
    expect(Stream).toMatchObject({ Video: 'Transcoding video · lower quality chosen', Audio: 'E-AC-3 · Direct play' })
  })

  it('leaves out what is not known', () => {
    const stats = { playerWidth: 0, playerHeight: 0, videoWidth: 0, videoHeight: 0, bufferAhead: 0 }
    expect(rows({ stats, audioNumber: 0 })).toEqual({ Player: { Engine: 'Browser', Buffer: '0.0 s' } })
  })
})
