/** The subtitle segment feed. moss serves a subtitle track (ASS, WebVTT or PGS) in segments on the stream's time grid: an HLS
    media playlist gives each segment's length, and a segment holds the cues or pictures that start in it. The feed reads the
    playlist once, then fetches the segments near the playhead and hands the content of each one to its consumer. */

import type { components } from '@kow/shared'

type StartSubtitle = NonNullable<components['schemas']['PlaybackResponse']['subtitle']>
/** Where a track's segments are, as the playback start answer gives them, with absolute URLs. */
export type SubtitleSegments = NonNullable<StartSubtitle['segments']>

/** One segment's place on the media clock, in seconds (the clock of `video.currentTime`). */
export interface SegmentRange {
  start: number
  end: number
  /** The segment's number, from its name in the playlist. The numbers can skip: a long key-frame interval takes several. */
  index: number
}

/** Segments fetched ahead of the one under the playhead. */
const AHEAD = 2
/** Requests in flight at one time. */
const MAX_IN_FLIGHT = 2
/** The waits before each new try of a request the server answered 503 (its read of that part of the file is still running). */
export const RETRY_MS = [1000, 2000]
/** The tries of one segment of pictures whose bytes the server cannot get: about half a minute. */
const SOURCE_TRIES = 15
/** A track of pictures fails when this many segments in a row cannot be read. */
const BROKEN_IN_ROW = 3
/** The empty rule's span of fetched media, in seconds. */
const EMPTY_SPAN = 10 * 60

/** The server-relative paths of the start answer made absolute against `base` (the API base). */
export function absoluteSegments(s: SubtitleSegments, base: string): SubtitleSegments {
  return {
    ...s,
    playlist_url: base + s.playlist_url,
    segment_url: base + s.segment_url,
    ...(s.header_url !== undefined && { header_url: base + s.header_url }),
  }
}

/** The segments of an HLS media playlist: the length from each `#EXTINF`, the number from the name on the line after it
    (`seg-12-t1.vtt`). Throws on a name without a number. */
export function parsePlaylist(text: string): SegmentRange[] {
  const ranges: SegmentRange[] = []
  let at = 0
  let length: number | undefined
  for (const line of text.split(/\r\n|\r|\n/)) {
    const duration = /^#EXTINF:\s*([\d.]+)/.exec(line)
    if (duration) { length = Number(duration[1]); continue }
    if (length === undefined || !line || line.startsWith('#')) continue
    const index = /(?:^|\/)seg-(\d+)/.exec(line)
    if (!index || !Number.isFinite(length)) throw new Error(`subtitles: cannot read the playlist entry ${line}`)
    ranges.push({ start: at, end: at + length, index: Number(index[1]) })
    at += length
    length = undefined
  }
  return ranges
}

/** The position (0-based, in playlist order) of the segment under `t`. Before the first segment it is the first, after the
    last it is the last. -1 for an empty playlist. */
export function segmentAt(ranges: SegmentRange[], t: number): number {
  let lo = 0, hi = ranges.length
  while (lo < hi) { const mid = (lo + hi) >> 1; if (ranges[mid]!.start <= t) lo = mid + 1; else hi = mid }
  return ranges.length ? Math.max(0, lo - 1) : -1
}

/** The segments to have at playhead `t`, most urgent first: the one under `t` (its words show now), then `AHEAD` after it,
    then, nearest first, the earlier ones whose range meets [t - lookback, t) (a cue that started there can still show). */
export function wanted(ranges: SegmentRange[], t: number, lookback: number): number[] {
  const target = segmentAt(ranges, t)
  if (target < 0) return []
  const out = [target]
  for (let p = target + 1; p <= target + AHEAD && p < ranges.length; p++) out.push(p)
  for (let p = target - 1; p >= 0 && ranges[p]!.end > t - lookback; p--) out.push(p)
  return out
}

/** The parts of one track already fetched, so a layer that is rebuilt (full and mini player, the file's look falling back to
    the viewer's) does not fetch them again. Only the last track is kept. */
interface Cached {
  key: string
  ranges?: SegmentRange[]
  header?: string
  /** What `read` made of each segment, by position in the playlist. A track has one format, so one `read`. */
  parts: Map<number, unknown>
}
let cache: Cached | undefined

function cacheFor(key: string): Cached {
  if (cache?.key !== key) cache = { key, parts: new Map() }
  return cache
}

function pause(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(resolve, ms)
    signal.addEventListener('abort', () => { clearTimeout(timer); reject(signal.reason) }, { once: true })
  })
}

/** An answer of the server that is not the content. */
class StatusError extends Error {
  readonly status: number
  /** The wait that the server asks for (`Retry-After`), in ms. */
  readonly retryAfter: number | undefined
  constructor(res: Response, url: string) {
    super(`subtitles: HTTP ${res.status} for ${url}`)
    this.status = res.status
    const seconds = Number(res.headers.get('Retry-After'))
    this.retryAfter = seconds > 0 ? seconds * 1000 : undefined
  }
}
const statusOf = (err: unknown) => (err instanceof StatusError ? err.status : undefined)

export const asText = (res: Response) => res.text()
export const asBytes = async (res: Response) => new Uint8Array(await res.arrayBuffer())

async function get<T>(url: string, signal: AbortSignal, read: (res: Response) => Promise<T>): Promise<T> {
  const res = await fetch(url, { signal })
  if (!res.ok) throw new StatusError(res, url)
  return await read(res)
}

/** The wait before the next try after the `tried`th one ended in `err`; undefined when there is none. A 503 says that the
    server still reads that part of the file: words are tried again after each wait of `RETRY_MS`, pictures for as long as they
    are wanted. For pictures a network that is away comes back too, and a 502 (the server could not get the bytes from the disk
    or the provider) can pass, but not for ever. */
function waitAfter(err: unknown, tried: number, pictures: boolean): number | undefined {
  const status = statusOf(err)
  const again = status === 503 ? pictures || tried <= RETRY_MS.length
    : pictures && (status === 502 ? tried < SOURCE_TRIES : err instanceof TypeError)
  if (!again) return undefined
  return (err instanceof StatusError && err.retryAfter) || (RETRY_MS[tried - 1] ?? RETRY_MS.at(-1))
}

/** Why a track cannot be shown: the server refused the link (it ended, or the access was taken away), or the track is bad. */
export type FeedFailure = 'refused' | 'broken'
const failureOf = (err: unknown): FeedFailure => {
  const status = statusOf(err)
  return status === 401 || status === 403 ? 'refused' : 'broken'
}

/** What a track of pictures (PGS) needs and a track of words does not: it is large, and its first picture can come after twenty
    minutes. The feed gives way to the video (it asks only while the video can play), keeps only the segments near the playhead,
    waits for a busy server, and goes on without a segment that cannot be had. It has no empty rule. */
export interface PictureRules {
  /** Seconds to keep on each side of the playhead. */
  keep: number
  /** A segment left that span. It comes again through `onSegment` when the playhead returns. */
  onDrop: (position: number) => void
}

export interface FeedOptions<T> {
  video: HTMLVideoElement
  segments: SubtitleSegments
  /** Ends the feed: every request stops, and nothing more is reported. */
  signal: AbortSignal
  /** Takes the content out of a segment's answer: `asText` or `asBytes`. */
  read: (res: Response) => Promise<T>
  pictures?: PictureRules
  /** The script header (`header_url`), before any segment. */
  onHeader?: (text: string) => void
  /** One segment's content, once per feed. Returns how many cues it holds, for the empty rule. */
  onSegment: (part: T, position: number, range: SegmentRange) => number
  /** The subtitles could not be loaded. Called at most once per feed. */
  onFail: (why: FeedFailure) => void
}

/** Starts a feed. It runs until `signal` aborts. */
export function startFeed<T>({ video, segments, signal, read, pictures, onHeader, onSegment, onFail }: FeedOptions<T>): void {
  const entry = cacheFor(segments.segment_url)
  const parts = entry.parts as Map<number, T>
  const lookback = segments.lookback_ms / 1000
  const urlOf = (pos: number) => segments.segment_url.replaceAll('{index}', String(ranges[pos]!.index))
  let ranges: SegmentRange[] = []
  let failed = false
  const fail = (why: FeedFailure) => {
    if (failed || signal.aborted) return
    failed = true
    onFail(why)
  }

  const delivered = new Set<number>()
  let cues = 0
  let covered = 0
  const deliver = (pos: number, part: T) => {
    if (signal.aborted || delivered.has(pos)) return
    delivered.add(pos)
    const range = ranges[pos]!
    cues += onSegment(part, pos, range)
    covered += range.end - range.start
    // The empty rule: the segments fetched so far hold zero cues in total AND those fetched segments together cover at least
    // 10 minutes of media. It must not fire on a silent opening: a show or film with no words in its first minutes has
    // fetched far less than 10 minutes of segments when the viewer is a few minutes in.
    if (!pictures && cues === 0 && covered >= EMPTY_SPAN) fail('broken')
  }

  /** The first read of a subtitle must not take a connection to the source from the video. */
  const clear = () => !pictures || (!video.seeking && video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA)

  /** The segments asked for and not here yet, each with its own end, so that a seek does not wait for the old place. */
  const asked = new Map<number, AbortController>()
  let running = 0
  const broken = new Set<number>()
  let brokenInRow = 0
  let queue: number[] = []

  /** One request. Gives the wait before the next try, when there is one. */
  const request = async (pos: number, tried: number, end: AbortSignal): Promise<number | undefined> => {
    running++
    try {
      const part = await get(urlOf(pos), end, read)
      if (end.aborted) return undefined
      brokenInRow = 0
      parts.set(pos, part)
      deliver(pos, part)
    } catch (err) {
      if (end.aborted) return undefined
      const wait = waitAfter(err, tried, !!pictures)
      if (wait !== undefined) return wait
      broken.add(pos)
      // 413: this one segment is larger than the server sends. That says nothing about the track.
      if (pictures && statusOf(err) === 413) return undefined
      brokenInRow++
      if (!pictures || failureOf(err) === 'refused' || brokenInRow >= BROKEN_IN_ROW) fail(failureOf(err))
    } finally {
      running--
    }
    return undefined
  }
  const load = async (pos: number) => {
    const end = new AbortController()
    asked.set(pos, end)
    try {
      for (let tried = 1; ; tried++) {
        const wait = await request(pos, tried, end.signal)
        // The place of a waiting segment goes to the next one.
        if (!signal.aborted) pump()
        if (wait === undefined) break
        await pause(wait, end.signal)
      }
    } catch { /* the wait was ended */ }
    if (asked.get(pos) === end) asked.delete(pos)
  }
  const pump = () => {
    while (running < MAX_IN_FLIGHT && queue.length && clear()) void load(queue.shift()!)
  }
  const forgetFar = (now: number, want: number[]) => {
    if (!pictures) return
    for (const pos of parts.keys()) {
      const range = ranges[pos]!
      if (want.includes(pos) || (range.end > now - pictures.keep && range.start < now + pictures.keep)) continue
      parts.delete(pos)
      if (delivered.delete(pos)) pictures.onDrop(pos)
    }
    for (const pos of broken) if (!want.includes(pos)) broken.delete(pos)
  }
  const evaluate = () => {
    const now = video.currentTime
    const want = wanted(ranges, now, lookback)
    for (const [pos, end] of asked) if (!want.includes(pos)) { asked.delete(pos); end.abort() }
    forgetFar(now, want)
    queue = []
    for (const pos of want) {
      const part = parts.get(pos)
      if (part !== undefined) deliver(pos, part)
      else if (!asked.has(pos) && !broken.has(pos)) queue.push(pos)
    }
    pump()
  }

  // `loadedmetadata` is left out: the player seeks to the resume point in its own handler of it, and the `seeking` that follows
  // gives the right playhead. A stream that starts at zero is read on `loadeddata`.
  const events = ['timeupdate', 'seeking', 'seeked', 'play', 'loadeddata', 'canplay']
  signal.addEventListener('abort', () => {
    for (const e of events) video.removeEventListener(e, evaluate)
    for (const end of asked.values()) end.abort()
  }, { once: true })

  const document = async (url: string) => {
    for (let tried = 1; ; tried++) {
      try {
        return await get(url, signal, asText)
      } catch (err) {
        const wait = signal.aborted ? undefined : waitAfter(err, tried, !!pictures)
        if (wait === undefined) throw err
        await pause(wait, signal)
      }
    }
  }
  const start = async () => {
    let header: string | undefined
    try {
      const playlist = entry.ranges ?? document(segments.playlist_url).then((text) => (entry.ranges = parsePlaylist(text)))
      const head = segments.header_url === undefined ? undefined : entry.header ?? document(segments.header_url).then((text) => (entry.header = text))
      ;[ranges, header] = await Promise.all([playlist, head])
    } catch (err) {
      fail(failureOf(err))
      return
    }
    if (signal.aborted) return
    if (header !== undefined) onHeader?.(header)
    for (const [pos, part] of [...parts].sort(([a], [b]) => a - b)) deliver(pos, part)
    for (const e of events) video.addEventListener(e, evaluate)
    // Before the stream's metadata the playhead is not yet where the picture will start.
    if (video.readyState >= HTMLMediaElement.HAVE_METADATA) evaluate()
  }
  if (clear()) void start()
  else video.addEventListener('canplay', () => void start(), { once: true, signal })
}
