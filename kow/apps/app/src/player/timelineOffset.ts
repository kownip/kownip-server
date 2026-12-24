// One position per frame, whatever engine plays it.
//
// kownip streams start at their first video frame, and a Watch Party room compares
// positions on that timeline. Native HLS (Safari) places each frame at its time
// on it. hls.js places a frame at `PTS - min(first audio PTS, first video DTS)`
// of the fragment it loads first, so its element time runs ahead of the stream
// timeline by however far the video's first PTS is after that point: the
// first frame's PTS-DTS delay on B-frame video, or the AAC priming frame
// (1024/48000 s) a transcode puts before the video. The offset is that
// difference, read from hls.js itself: where the playlist puts a fragment, and
// where hls.js put the fragment's first video frame.

/** What hls.js reports for a fragment; the fields this file reads. */
interface Frag {
  level?: number
  sn?: number | string
  start?: number
  type?: string
  elementaryStreams?: { video?: { startPTS?: number | null } | null }
}

/** The payloads of the two events this file listens to. */
interface HlsData {
  level?: number
  details?: { fragments?: Frag[] }
  frag?: Frag
}

interface HlsLike {
  on(event: string, cb: (event: string, data: HlsData) => void): void
}

interface HlsEvents {
  LEVEL_LOADED: string
  FRAG_PARSED: string
}

/** Room position minus element time, in ms. Native playback is 0; hls.js is 0 or a little below. */
export type TimelineOffset = () => number

const registry = new WeakMap<object, TimelineOffset>()

/** The offset of the stream attached to `el`: 0 when nothing registered one (native HLS, a plain file). */
export function timelineOffsetMs(el: object | null): number {
  return (el && registry.get(el)?.()) || 0
}

/** True when an engine that shifts the timeline (hls.js) registered an offset for `el`. */
export function hasTimelineOffset(el: object | null): boolean {
  return !!el && registry.has(el)
}

export function registerTimelineOffset(el: object, offset: TimelineOffset | null): void {
  if (offset) registry.set(el, offset)
  else registry.delete(el)
}

const steps = new WeakMap<object, { to: number; ms: number }>()

/** Moves a paused element forward to `to` (seconds), the first picture after the place it was asked for. */
export function stepForward(el: { currentTime: number }, to: number): void {
  steps.set(el, { to, ms: (to - el.currentTime) * 1000 })
  el.currentTime = to
}

/** How far (ms) the element is after the place it was asked for, while it stays where `stepForward` put it. */
export function steppedMs(el: { currentTime: number }): number {
  const step = steps.get(el)
  return step && Math.abs(el.currentTime - step.to) < 0.001 ? step.ms : 0
}

/** A room position (ms on the stream timeline) from the element's time (ms). */
export const roomMs = (elementMs: number, offsetMs: number): number => elementMs + offsetMs

/** The element's time (ms) of a room position (ms on the stream timeline). */
export const elementMs = (roomPositionMs: number, offsetMs: number): number => roomPositionMs - offsetMs

/**
 * The offset of an hls.js player: the playlist's start of a fragment minus the
 * time hls.js gave its first video frame, as of the latest fragment with video
 * it parsed. Playlist starts are copied when a level loads, before hls.js moves
 * fragment starts to the media's own times.
 */
export function trackHlsOffset(hls: HlsLike, events: HlsEvents): TimelineOffset {
  const playlistStart = new Map<string, number>()
  let offsetMs = 0
  let latchedLevel: number | undefined
  hls.on(events.LEVEL_LOADED, (_e, data) => {
    for (const f of data.details?.fragments ?? []) {
      const key = `${f.level ?? data.level}/${f.sn}`
      if (!playlistStart.has(key) && Number.isFinite(f.start)) playlistStart.set(key, f.start!)
    }
  })
  hls.on(events.FRAG_PARSED, (_e, data) => {
    const f = data.frag
    const video = f?.elementaryStreams?.video?.startPTS
    if (!f || (f.type && f.type !== 'main') || typeof video !== 'number' || !Number.isFinite(video)) return
    const start = playlistStart.get(`${f.level}/${f.sn}`)
    if (start === undefined) return
    // Latch once per quality level so cumulative #EXTINF rounding across later fragments cannot shift the clock mid-play.
    if (latchedLevel === f.level) return
    latchedLevel = f.level
    offsetMs = (start - video) * 1000
  })
  return () => offsetMs
}
