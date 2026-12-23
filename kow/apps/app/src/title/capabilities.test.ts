import { expect, test, vi } from 'vitest'
import type { components } from '@kow/shared'
import { playsDolbyVision, videoLimits } from './capabilities'
import { needsTranscode } from './specs'

vi.mock('hls.js', () => ({ default: { isSupported: () => true, getMediaSource: () => undefined } }))

const yes = () => true
const no = () => false

test('Dolby Vision is claimed only when every engine that may play the stream decodes it', () => {
  // Chrome and Firefox play through HLS.js; what their own HLS says does not count.
  expect(playsDolbyVision('hlsjs', yes, no)).toBe(false)
  expect(playsDolbyVision('hlsjs', no, yes)).toBe(true)
  // Safari hands an HDR stream to HLS.js on a display without HDR.
  expect(playsDolbyVision('native', yes, yes)).toBe(true)
  expect(playsDolbyVision('native', yes, no)).toBe(false)
  expect(playsDolbyVision('native', no, yes)).toBe(false)
})

test('the profile lists every HDR format with Dolby Vision, and says nothing without it', () => {
  expect(videoLimits(true)).toEqual([{ codec: 'hevc', hdr: ['hdr10', 'hlg', 'dolby_vision'] }])
  expect(videoLimits(false)).toEqual([])
})

test('a Dolby Vision file with no base layer to fall back to is marked as transcoded', () => {
  const file = (video: Partial<components['schemas']['Track']>): components['schemas']['VideoFile'] => ({
    id: 'f1', playable: true, tracks: [{ type: 'video', number: 1, default: true, forced: false, codec: 'h264', ...video }],
  })
  expect(needsTranscode(file({}))).toBe(false)
  expect(needsTranscode(file({ hdr_format: 'dolby_vision' }))).toBe(true)
  expect(needsTranscode(file({ hdr_format: 'dolby_vision', hdr_base: 'hdr10' }))).toBe(false)
})
