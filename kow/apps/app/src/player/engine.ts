import Hls from 'hls.js'
import type { PlaybackFailure } from './mediaError'
import { registerTimelineOffset, trackHlsOffset } from './timelineOffset'

export type PlaybackEngine = 'hlsjs' | 'native'

const ownUserAgent = () => (typeof navigator === 'undefined' ? '' : navigator.userAgent)

/** Safari, and every browser on iOS. */
export function isWebKit(userAgent = ownUserAgent()): boolean {
  return /iPad|iPhone|iPod/.test(userAgent)
    || (/Safari\//.test(userAgent) && !/Chrome\/|Chromium\/|Edg\/|OPR\/|Android/.test(userAgent))
}

/** Safari and iOS keep native HLS; other browsers use HLS.js when MSE is supported. */
export function playbackEngine(userAgent = ownUserAgent()): PlaybackEngine {
  return !isWebKit(userAgent) && Hls.isSupported() ? 'hlsjs' : 'native'
}

/**
 * Safari's native HLS drops PQ and HLG variants on a display that can't show HDR, so a master with only those
 * has nothing to play there. HLS.js (ManagedMediaSource) tone-maps them instead.
 */
export function hdrOnly(master: string): boolean {
  const ranges = [...master.matchAll(/^#EXT-X-STREAM-INF:(.*)$/gm)]
    .map(([, attrs]) => /(?:^|,)VIDEO-RANGE=([A-Z]+)/.exec(attrs!)?.[1] ?? 'SDR')
  return ranges.length > 0 && ranges.every((range) => range !== 'SDR')
}

/** Native HLS on a display without HDR, where HLS.js could take an HDR-only stream instead. */
function sdrDisplayWithFallback(): boolean {
  return Hls.isSupported() && typeof matchMedia === 'function' && !matchMedia('(dynamic-range: high)').matches
}

/** What HLS.js knows about the stream it plays. */
export interface HlsStats {
  version: string
  /** The codecs of the stream as its playlist names them ("avc1.640028"). */
  videoCodec?: string
  audioCodec?: string
  /** The measured download speed, in bits per second. */
  bandwidth?: number
}

const hlsPlayers = new WeakMap<HTMLVideoElement, Hls>()

/** The HLS.js facts of the stream on `video`; undefined when the browser plays it with its own HLS. */
export function hlsStats(video: HTMLVideoElement): HlsStats | undefined {
  const hls = hlsPlayers.get(video)
  if (!hls) return undefined
  const level = hls.levels[hls.currentLevel] ?? hls.levels[0]
  return {
    version: Hls.version,
    videoCodec: level?.videoCodec,
    audioCodec: level?.audioCodec,
    // Until HLS.js has measured a download, its estimate is only its default.
    bandwidth: hls.bandwidthEstimate !== hls.config.abrEwmaDefaultEstimate && hls.bandwidthEstimate > 0 ? hls.bandwidthEstimate : undefined,
  }
}

/** Own the transport for one source; disposing also aborts its requests/workers. `startAt` (seconds) is where playback
    begins: HLS.js loads from there. Native HLS has no such option and starts at 0, so the caller still seeks to it. */
export function attachPlayback(video: HTMLVideoElement, src: string, startAt: number, onFailure: (failure: PlaybackFailure) => void): () => void {
  let player: Hls | undefined
  const abort = new AbortController()
  const start = (engine: PlaybackEngine) => {
    if (abort.signal.aborted) return
    if (engine === 'native') {
      video.src = src
      return
    }
    player = new Hls({
      startPosition: startAt,
      // Kow loads the selected subtitle document and draws it with Preferences.
      enableWebVTT: false,
      enableIMSC1: false,
      enableCEA708Captions: false,
    })
    player.on(Hls.Events.ERROR, (_event, data) => {
      if (!data.fatal) return // HLS.js handles retryable failures itself.
      const message = data.type === Hls.ErrorTypes.NETWORK_ERROR
        ? 'The video could not be loaded because of a network problem. Check your connection and try again.'
        : data.type === Hls.ErrorTypes.MEDIA_ERROR
          ? 'The browser could not decode the video or audio stream. Try a lower video quality.'
          : 'The player could not load this stream. Try again or choose a lower video quality.'
      // Avoid exposing signed stream URLs from loader errors.
      onFailure({ message, details: `HLS.js: ${data.type} (${data.details})` })
      player?.stopLoad()
    })
    registerTimelineOffset(video, trackHlsOffset(player, Hls.Events))
    hlsPlayers.set(video, player)
    player.attachMedia(video)
    player.loadSource(src)
  }
  const engine = playbackEngine()
  if (engine === 'native' && sdrDisplayWithFallback()) {
    // Native stays the choice when the master can't be read; its own load then reports the failure.
    fetch(src, { signal: abort.signal })
      .then((res) => (res.ok ? res.text() : ''))
      .then((master) => start(hdrOnly(master) ? 'hlsjs' : 'native'), () => start('native'))
  } else {
    start(engine)
  }
  return () => {
    abort.abort()
    registerTimelineOffset(video, null)
    hlsPlayers.delete(video)
    player?.destroy()
    video.pause()
    video.removeAttribute('src')
    video.load()
  }
}
