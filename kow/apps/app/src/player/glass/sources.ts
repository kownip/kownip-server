import { afterSilence, everyFrame } from '@kow/shared'
import type { Picture } from './renderer'

/** A moving picture that the glass lies on. */
export interface GlassSource {
  /** Its element: where the picture is, and how opaque. */
  readonly element: HTMLElement
  /** The frame to draw now; undefined while there is none. */
  picture(): Picture | undefined
  /** Calls `fresh` for each new frame until the returned call. */
  watch(fresh: () => void): () => void
  /** Frames shown and lost so far, when the element counts them. */
  frames?(): { total: number; dropped: number } | undefined
  /** Calls `changed` when another video comes in. */
  onNew?(changed: () => void): () => void
}

const LOST_MS = 1000 // no frame callback for this long while the video moves on: the request is lost
const SETTLE_MS = 250

/** The player's video. New frames come from `requestVideoFrameCallback`. A browser without it, or one that lost the
    request (Safari does after some pauses and seeks), is asked at each screen frame if the time has moved. */
export function videoSource(v: HTMLVideoElement): GlassSource {
  let hasFrames = 'requestVideoFrameCallback' in HTMLVideoElement.prototype
  return {
    element: v,
    picture: () => (v.readyState >= 2 && v.videoWidth > 0 ? { image: v, w: v.videoWidth, h: v.videoHeight } : undefined),
    frames: () => {
      const q = v.getVideoPlaybackQuality?.()
      return q && { total: q.totalVideoFrames, dropped: q.droppedVideoFrames }
    },
    onNew(changed) {
      v.addEventListener('emptied', changed)
      return () => v.removeEventListener('emptied', changed)
    },
    watch(fresh) {
      let at = v.currentTime
      let end = () => {}
      const ask = () => {
        end()
        if (!hasFrames) {
          end = v.paused ? () => {} : everyFrame(() => {
            if (v.currentTime !== at) { at = v.currentTime; fresh() }
            return true
          })
          return
        }
        const frame = v.requestVideoFrameCallback(() => { fresh(); ask() })
        at = v.currentTime
        const late = v.paused ? undefined : afterSilence(LOST_MS, () => { if (v.currentTime !== at) hasFrames = false; ask() })
        end = () => { v.cancelVideoFrameCallback(frame); late?.() }
      }
      let settled: (() => void) | undefined
      const moved = () => {
        ask()
        fresh()
        settled?.()
        // Safari can say `seeked` before the new frame is there to read, so it is read once more a little later.
        settled = v.paused ? afterSilence(SETTLE_MS, fresh) : undefined
      }
      const off = new AbortController()
      for (const type of ['play', 'pause', 'seeked', 'loadeddata', 'resize']) v.addEventListener(type, moved, { signal: off.signal })
      ask()
      return () => { off.abort(); end(); settled?.() }
    },
  }
}
