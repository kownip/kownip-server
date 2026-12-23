import type { components } from '@kow/shared'
import Hls from 'hls.js'
import { playbackEngine } from '../player/engine'

type VideoLimit = components['schemas']['VideoLimit']

/** Codecs worth asking the browser about, by the name moss uses, with an RFC 6381 string for a typical stream.
    H.264 and AAC are not here: every browser that plays HLS has them, so the profile always lists them. */
const VIDEO = {
  hevc: 'hvc1.1.6.L93.B0',
  av1: 'av01.0.05M.08',
  vp9: 'vp09.00.10.08',
}
/** Dolby Vision with no HDR10, HLG or SDR base layer (profile 5). Any other decoder shows it in purple and green, so moss
    sends it only to a browser that says it has a Dolby Vision decoder. Other profiles play as their base layer. */
const DOLBY_VISION = 'dvh1.05.06'
const AUDIO = {
  ac3: 'ac-3',
  eac3: 'ec-3',
  opus: 'opus',
  flac: 'flac',
  mp3: 'mp4a.6B',
}

/** Whether the browser plays HLS with this codec. Safari answers for its native player; others have none, and say no. */
export type Probe = (codec: string) => boolean

/** Asks a `<video>` element, which is what plays the stream. */
export function nativeProbe(): Probe {
  if (typeof document === 'undefined') return () => false
  const el = document.createElement('video')
  return (codec) => el.canPlayType(`application/vnd.apple.mpegurl; codecs="${codec}"`) !== ''
}

/** Probe the transport actually used by the player, rather than native HLS on Chromium. */
export function playbackProbe(): Probe {
  return playbackEngine() === 'native' ? nativeProbe() : mseProbe()
}

function mseProbe(): Probe {
  const source = Hls.getMediaSource()
  return (codec) => {
    const type = /^(hvc1|dvh1|av01|vp09)/.test(codec) ? 'video' : 'audio'
    return source?.isTypeSupported(`${type}/mp4; codecs="${codec}"`) ?? false
  }
}

/** Whether every engine that may play the stream here decodes Dolby Vision: Safari hands an HDR stream to HLS.js on a
    display without HDR. */
export function playsDolbyVision(engine = playbackEngine(), native = nativeProbe(), mse = mseProbe()): boolean {
  if (engine === 'hlsjs') return mse(DOLBY_VISION)
  return native(DOLBY_VISION) && (!Hls.isSupported() || mse(DOLBY_VISION))
}

/** The limits to send with the profile. moss takes a codec with no limits to show every HDR format but Dolby Vision. */
export function videoLimits(dolbyVision: boolean): VideoLimit[] {
  return dolbyVision ? [{ codec: 'hevc', hdr: ['hdr10', 'hlg', 'dolby_vision'] }] : []
}

/** The codecs this browser decodes, to send with a playback request so moss only transcodes what it has to. */
export function codecsFor(probe: Probe): { video: string[]; audio: string[] } {
  const pick = (table: Record<string, string>) => Object.entries(table).filter(([, codec]) => probe(codec)).map(([name]) => name)
  return { video: ['h264', ...pick(VIDEO)], audio: ['aac', ...pick(AUDIO)] }
}
