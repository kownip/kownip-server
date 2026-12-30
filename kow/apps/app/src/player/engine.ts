import Hls from 'hls.js'
import { afterSilence } from '@kow/shared'
import { NETWORK_PROBLEM, type PlaybackFailure } from './mediaError'
import { registerTimelineOffset, stepForward, trackHlsOffset } from './timelineOffset'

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

const HOLE_MS = 300 // the time hls.js has to fill the hole itself
const HOLE_S = 2 // a longer one is not the start of a segment

/** Where the buffer begins when the video waits right before it, in seconds. */
function bufferAhead({ buffered, currentTime }: HTMLVideoElement): number | undefined {
  for (let i = 0; i < buffered.length; i++) {
    if (buffered.end(i) <= currentTime) continue
    const start = buffered.start(i)
    return start > currentTime && start - currentTime <= HOLE_S ? start : undefined
  }
  return undefined
}

/** Steps over a hole in front of the picture while the video is paused. HLS.js does it only while the video plays, and kow plays only
    when there is a picture: the film would load for ever.
    Such a hole is normal in a film with open GOPs (x265 makes them by default, and Blu-ray discs have them). A segment begins with
    frames that need the segment before it. The browser drops them when it starts there, so the first tenths of a second are missing. */
function stepOverHoles(video: HTMLVideoElement, player: Hls): () => void {
  let wait: (() => void) | undefined
  const stop = () => { wait?.(); wait = undefined }
  /** A fragment at or before the picture is on its way: it can fill the hole. */
  const coming = () => [player.inFlightFragments.main, player.inFlightFragments.audio]
    .some((one) => one?.frag && one.frag.start <= video.currentTime && !['IDLE', 'STOPPED', 'ENDED', 'ERROR'].includes(one.state))
  const look = () => {
    if (wait || !video.paused || !video.seeking || bufferAhead(video) === undefined) return
    wait = afterSilence(HOLE_MS, () => {
      wait = undefined
      if (coming()) { look(); return }
      const to = bufferAhead(video)
      if (video.paused && video.seeking && to !== undefined) stepForward(video, to)
    })
  }
  player.on(Hls.Events.FRAG_BUFFERED, look)
  video.addEventListener('seeking', look)
  return () => { stop(); video.removeEventListener('seeking', look) }
}

/** moss tried this conversion twice and says that it can never work. Any other failure can pass. */
const CONVERSION_REFUSED: PlaybackFailure = {
  message: "The server can't convert this video. Choose the original quality or a different version, if there is one.",
  details: 'conversion_refused',
  retry: false,
}
const isRefusal = (reason: string | null | undefined) => reason === 'conversion_refused'
const REASON_HEADER = 'X-Kownip-Unavailable'

/** The reason in the answer that made HLS.js report an error, from its XMLHttpRequest. */
function answeredReason(details: unknown): string | null {
  return details instanceof XMLHttpRequest && details.readyState >= XMLHttpRequest.HEADERS_RECEIVED ? details.getResponseHeader(REASON_HEADER) : null
}

/** What a request that failed says of the server, from the HTTP status of the answer (0 or nothing: there was none). */
function awayAfter(status = 0): PlaybackFailure['away'] {
  if (status === 0 || (status >= 502 && status <= 504)) return 'silent' // also a proxy that waits for its server
  return status === 404 || status === 410 ? 'forgotten' : undefined
}

/** Native HLS does not show the answers of the server. After a refusal the playlist gives the same one, so ask for that. */
function askWhenStuck(video: HTMLVideoElement, src: string, signal: AbortSignal, onFailure: (failure: PlaybackFailure) => void): void {
  const ask = () => void fetch(src, { signal }).then((res) => { if (isRefusal(res.headers.get(REASON_HEADER))) onFailure(CONVERSION_REFUSED) }, () => {})
  video.addEventListener('error', ask, { signal })
  video.addEventListener('stalled', ask, { signal })
}

/** Own the transport for one source; disposing also aborts its requests/workers. `startAt` (seconds) is where playback
    begins: HLS.js loads from there. Native HLS has no such option and starts at 0, so the caller still seeks to it. */
export function attachPlayback(video: HTMLVideoElement, src: string, startAt: number, onFailure: (failure: PlaybackFailure) => void): () => void {
  let player: Hls | undefined
  let endHoles: (() => void) | undefined
  const abort = new AbortController()
  const start = (engine: PlaybackEngine) => {
    if (abort.signal.aborted) return
    if (engine === 'native') {
      askWhenStuck(video, src, abort.signal, onFailure)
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
      if (isRefusal(answeredReason(data.networkDetails))) {
        onFailure(CONVERSION_REFUSED)
        player?.stopLoad()
        return
      }
      if (!data.fatal) return // HLS.js handles retryable failures itself.
      const message = data.type === Hls.ErrorTypes.NETWORK_ERROR
        ? NETWORK_PROBLEM
        : data.type === Hls.ErrorTypes.MEDIA_ERROR
          ? 'The browser could not decode the video or audio stream. Try a lower video quality.'
          : 'The player could not load this stream. Try again or choose a lower video quality.'
      // Avoid exposing signed stream URLs from loader errors.
      const away = data.type === Hls.ErrorTypes.NETWORK_ERROR ? awayAfter(data.response?.code) : undefined
      onFailure({ message, details: `HLS.js: ${data.type} (${data.details})`, ...(away && { away }) })
      player?.stopLoad()
    })
    registerTimelineOffset(video, trackHlsOffset(player, Hls.Events))
    hlsPlayers.set(video, player)
    endHoles = stepOverHoles(video, player)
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
    endHoles?.()
    player?.destroy()
    video.pause()
    video.removeAttribute('src')
    video.load()
  }
}
