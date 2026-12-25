import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, waitFor } from '@testing-library/react'
import { EMPTY_LAYERS, SUBTITLE_PRESETS, SUBTITLE_STYLE, SubtitleCue, writeStored } from '@kow/shared'
import { Subtitles } from './Subtitles'
import { VttLayer } from './VttLayer'

afterEach(() => { cleanup(); vi.restoreAllMocks(); localStorage.clear() })

const PLAYLIST = '#EXTM3U\n#EXTINF:10,\nseg-0-t1.vtt\n#EXT-X-ENDLIST\n'
const VTT = 'WEBVTT\n\n00:00:00.000 --> 00:00:09.000\nHello\n'
const HEADER = '[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Alignment\nStyle: Default,2\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n'
const LINE = 'Dialogue: 0,0:00:00.00,0:00:09.00,Default,,0,0,0,,Hello'

// Both text layers of the player, with every ready-made look.
const cases = SUBTITLE_PRESETS.flatMap((preset) => (['vtt', 'ass'] as const).map((format) => [preset.id, format, preset.style] as const))
test.each(cases)('the preset %s is what the player draws (%s track)', async (id, format, style) => {
  writeStored(SUBTITLE_STYLE, { ...EMPTY_LAYERS, preset: id })
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const url = String(input)
    return new Response(url.endsWith('.m3u8') ? PLAYLIST : url.includes('header') ? HEADER : format === 'vtt' ? VTT : LINE)
  })
  const drawn = render(<SubtitleCue text="Hello" style={style} />).container.innerHTML
  cleanup()
  const video = { current: document.createElement('video') }
  Object.defineProperties(video.current, { currentTime: { value: 1 }, readyState: { value: 1 } })
  const base = `/${id}-${format}`
  const segments = { playlist_url: `${base}/subs.m3u8`, segment_url: `${base}/seg-{index}`, lookback_ms: 30_000, ...(format === 'ass' ? { header_url: `${base}/header.ass` } : {}) }
  const props = { video, segments, onFail: () => {}, onFallback: () => {} }
  const { container } = render(format === 'vtt' ? <VttLayer {...props} /> : <Subtitles {...props} />)
  await waitFor(() => expect(container.querySelector('.pl-subs')!.innerHTML).toBe(drawn))
})
