import { useEffect, useEffectEvent, type RefObject } from 'react'
import { PgsRenderer } from 'libpgs'
// Vite does not find the worker inside the package, so it is handed over by name.
import workerUrl from 'libpgs/dist/libpgs.worker.js?url'
import { asBytes, startFeed, type FeedFailure, type SubtitleSegments } from './feed'
import { indexAt, joinPieces, readSup, type HeldPiece } from './pgs'

/** Seconds of pictures kept on each side of the playhead: more than the feed's lookback, and little enough for a phone. */
const KEEP = 60

interface PgsLayerProps {
  video: RefObject<HTMLVideoElement | null>
  /** The PGS track's segments, absolute. */
  segments: SubtitleSegments
  /** The track cannot be shown. A busy server or one bad segment is not a failure. */
  onFail: (why: FeedFailure) => void
}

/** A PGS track drawn in the browser: libpgs paints each picture on a canvas over the video. The canvas goes directly after the
    video, so the controls stay over it, and each renderer gets a new canvas: a worker takes the canvas over as an
    OffscreenCanvas, and a canvas is taken over only once. The `.sup` times are on the clock of the file, as are
    `video.currentTime` and the ASS cues.

    libpgs cannot add to a loaded document, so the held segments are joined and loaded again when one comes or goes. libpgs reads
    and paints in its worker, and a load does not touch the canvas, so the picture stays until the next draw. */
export default function PgsLayer({ video, segments, onFail }: PgsLayerProps) {
  const fail = useEffectEvent(onFail)
  useEffect(() => {
    const el = video.current
    if (!el) return
    const abort = new AbortController()
    const { signal } = abort
    const board = document.createElement('canvas')
    board.className = 'pl-pgs'
    board.setAttribute('aria-hidden', 'true')
    el.after(board)
    let renderer: PgsRenderer | undefined
    const held = new Map<number, HeldPiece>()
    let times: number[] = []
    // The display set that libpgs drew last. A new libpgs takes 0 as drawn.
    let drawn = 0
    let loading = false
    let changed = false

    // Not during a load: an index from the old document would draw another picture of the new one. For the same reason libpgs is
    // not given the video, which it would follow by itself.
    const draw = () => {
      if (loading || !renderer || !times.length) return
      renderer.renderAtTimestamp(el.currentTime)
      drawn = indexAt(times, el.currentTime)
    }
    const load = async (to: PgsRenderer) => {
      changed = true
      if (loading) return
      loading = true
      try {
        while (changed) {
          changed = false
          // libpgs draws only when the index changes, and a load does not reset the index it drew last: another picture at that
          // index would not be drawn. One more blank at the front moves the picture of this moment to another index.
          let doc = joinPieces(held.values(), 1)
          if (indexAt(doc.times, el.currentTime) === drawn) doc = joinPieces(held.values(), 2)
          await to.loadFromBuffer(doc.buffer)
          if (signal.aborted) return
          times = doc.times
        }
        loading = false
        // The playhead reached the index drawn last while the document loaded: go to it over "no picture".
        if (indexAt(times, el.currentTime) === drawn) to.renderAtTimestamp(-1)
        draw()
      } catch {
        if (signal.aborted) return
        abort.abort()
        fail('broken')
      }
    }

    // `timeupdate` comes about four times a second: on its own, a picture could show a quarter second late.
    let stop = () => {}
    const tick = () => {
      draw()
      if ('requestVideoFrameCallback' in el) {
        const id = el.requestVideoFrameCallback(tick)
        stop = () => el.cancelVideoFrameCallback(id)
      } else {
        const id = requestAnimationFrame(tick)
        stop = () => cancelAnimationFrame(id)
      }
    }
    for (const e of ['timeupdate', 'seeked']) el.addEventListener(e, draw, { signal })

    try {
      const made = renderer = new PgsRenderer({ canvas: board, workerUrl, aspectRatio: 'contain' })
      tick()
      startFeed({
        video: el,
        segments,
        signal,
        read: asBytes,
        pictures: { keep: KEEP, onDrop: (position) => { held.delete(position); void load(made) } },
        onSegment: (bytes, position, range) => {
          const piece = readSup(bytes)
          held.set(position, { ...piece, position, end: range.end })
          void load(made)
          return piece.times.length
        },
        onFail: (why) => fail(why),
      })
    } catch {
      fail('broken')
    }
    return () => {
      abort.abort()
      stop()
      renderer?.dispose()
      board.remove()
    }
  }, [video, segments])
  return null
}
