import { afterSilence, everyFrame } from '@kow/shared'
import type { Picture } from './renderer'
import type { Count, Frames } from './support'

/** A moving picture that the glass lies on. */
export interface GlassSource {
  /** Its element: where the picture is, and how opaque. */
  readonly element: HTMLElement
  /** The frame to draw now; undefined while there is none. */
  picture(): Picture | undefined
  /** Calls `fresh` for each new frame until the returned call. */
  watch(fresh: () => void): () => void
  /** Frames shown and lost so far, when the element counts them. */
  frames?(): Frames | undefined
  /** Follows the video until the returned call: `frames` knows the steady stretches from here on. Calls `changed` when another video
      comes in. */
  follow?(changed: () => void): () => void
}

const LOST_MS = 1000 // no frame callback for this long while the video shows new frames: the request is lost
const SETTLE_MS = 250
const CALM_MS = 3000 // after a break the video loses frames until it has caught up
const FILM_S = 0.15 // this much of a film has a new frame

/** What the video does at a break of its steady play. */
const BREAKS = ['loadstart', 'loadeddata', 'resize', 'play', 'playing', 'waiting', 'seeking', 'seeked', 'ratechange']

/** The player's video. New frames come from `requestVideoFrameCallback`. A browser without it is asked at each screen frame if the time
    has moved. So is one that lost the request (Safari does after some pauses and seeks), until its callbacks are back. */
export function videoSource(v: HTMLVideoElement): GlassSource {
  const hasFrames = 'requestVideoFrameCallback' in HTMLVideoElement.prototype
  const counts = (): Count | undefined => {
    const q = v.getVideoPlaybackQuality?.()
    return q && { total: q.totalVideoFrames, dropped: q.droppedVideoFrames }
  }
  const goes = () => v.readyState >= 3 && !v.seeking && !v.paused
  let steady: Count | undefined
  return {
    element: v,
    picture: () => (v.readyState >= 2 && v.videoWidth > 0 ? { image: v, w: v.videoWidth, h: v.videoHeight } : undefined),
    frames: () => {
      const now = counts()
      return now && { ...now, steady: goes() && !document.hidden ? steady : undefined, kind: `${v.videoWidth}x${v.videoHeight}@${v.playbackRate}` }
    },
    follow(changed) {
      let calmAt = 0
      const broke = () => { steady = undefined; calmAt = performance.now() + CALM_MS }
      const off = new AbortController()
      const { signal } = off
      for (const type of BREAKS) v.addEventListener(type, broke, { signal })
      document.addEventListener('visibilitychange', broke, { signal })
      // Not `emptied`: the browser drops that one when the next film is loaded at once.
      v.addEventListener('loadstart', changed, { signal })
      let last = { at: v.currentTime, total: counts()?.total }
      v.addEventListener('timeupdate', () => {
        const now = counts()
        const at = v.currentTime
        if (at - last.at >= FILM_S || at < last.at) {
          // The sound can go on without new pictures. No event tells it, and the video loses those frames when they come.
          if (now?.total === last.total) broke()
          last = { at, total: now?.total }
        }
        if (performance.now() >= calmAt) steady ??= now
      }, { signal })
      broke()
      return () => off.abort()
    },
    watch(fresh) {
      let end = () => {}
      /** Asks for the next frame. `poll`: also looks at each screen frame, as the request before this one was lost. */
      const ask = (poll: boolean) => {
        end()
        const frame = hasFrames ? v.requestVideoFrameCallback(() => { fresh(); ask(false) }) : undefined
        const { currentTime: from } = v
        const { total } = counts() ?? {}
        const late = v.paused || !hasFrames ? undefined : afterSilence(LOST_MS, () => {
          // A jump moves the time too, and the sound can go on without new pictures. Neither is a lost request.
          ask(goes() && v.currentTime !== from && (!total || counts()?.total !== total))
        })
        let at = from
        const polled = v.paused || (hasFrames && !poll) ? undefined : everyFrame(() => {
          if (v.currentTime !== at) { at = v.currentTime; fresh() }
          return true
        })
        end = () => { if (frame !== undefined) v.cancelVideoFrameCallback(frame); late?.(); polled?.() }
      }
      let settled: (() => void) | undefined
      const moved = () => {
        ask(false)
        fresh()
        settled?.()
        // Safari can say `seeked` before the new frame is there to read, so it is read once more a little later.
        settled = v.paused ? afterSilence(SETTLE_MS, fresh) : undefined
      }
      const off = new AbortController()
      for (const type of ['play', 'pause', 'seeked', 'loadeddata', 'resize']) v.addEventListener(type, moved, { signal: off.signal })
      ask(false)
      return () => { off.abort(); end(); settled?.() }
    },
  }
}
