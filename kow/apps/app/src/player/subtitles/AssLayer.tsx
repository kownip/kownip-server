import { useEffect, useEffectEvent, type RefObject } from 'react'
import JASSUB from 'jassub'
// Vite does not follow the `new URL(..., import.meta.url)` defaults inside the package, so each file is handed over by name.
import workerUrl from 'jassub/dist/worker/worker.js?worker&url'
import wasmUrl from 'jassub/dist/wasm/jassub-worker.wasm?url'
import modernWasmUrl from 'jassub/dist/wasm/jassub-worker-modern.wasm?url'
import wasmWorkerUrl from 'jassub/dist/wasm/jassub-worker.js?url'
import modernWasmWorkerUrl from 'jassub/dist/wasm/jassub-worker-modern.js?url'
import defaultFontUrl from 'jassub/dist/default.woff2?url'
import { folderOf, streamAttachmentFonts } from './fonts'
import { dialogueLines } from './ass'
import { asText, startFeed, type SubtitleSegments } from './feed'

interface AssLayerProps {
  video: RefObject<HTMLVideoElement | null>
  /** The ASS track's segments, absolute. */
  segments: SubtitleSegments
  /** libass could not draw the file (no WebAssembly): the viewer's style can stand in. */
  onFail: () => void
  /** The subtitles did not load, or they hold no cue (see the feed's empty rule): there is nothing to draw in any style. */
  onMissing: () => void
}

/** The file's own look: libass draws the script over the picture, with the fonts the file carries. libass starts from the
    script header alone and the default font, each segment's new `Dialogue:` lines are added as they arrive, and so is each of
    the file's fonts (a font is redrawn in as it comes, so none of them holds the first line). The canvas is put next to the
    video by JASSUB and follows its box, so it sits under the controls that come after it. */
export default function AssLayer({ video, segments, onFail, onMissing }: AssLayerProps) {
  const fail = useEffectEvent(onFail)
  const missing = useEffectEvent(onMissing)
  useEffect(() => {
    const el = video.current
    if (!el) return
    const headerUrl = segments.header_url
    if (headerUrl === undefined) { missing(); return }
    const abort = new AbortController()
    let jassub: JASSUB | undefined
    let gone = false
    // libass, once it is ready: the header comes first, then each segment's lines in turn. `undefined` when it could not start.
    let drawing: Promise<JASSUB | undefined> = Promise.resolve(undefined)
    // libass once it has started (or could not): the fonts wait for this, not for the lines.
    let started: (j: JASSUB | undefined) => void = () => {}
    const ready = new Promise<JASSUB | undefined>((resolve) => { started = resolve })
    const broken = () => { if (!gone) fail(); return undefined }
    void streamAttachmentFonts(folderOf(headerUrl), abort.signal, (font) => {
      void ready.then(async (j) => {
        if (!j || gone) return
        await j.renderer.addFonts([font])
        // libass picks the font up from the next frame; a paused picture is drawn again now.
        if (!gone) await j.resize()
      }).catch(() => {})
    })
    // libass adds every line it is given (ass_process_data does not skip a line it has), so a line that comes again in a
    // lookback segment is dropped here. The whole line is the key: it holds the start, the end and the text.
    const seen = new Set<string>()
    startFeed({
      video: el,
      segments,
      signal: abort.signal,
      read: asText,
      onFail: () => missing(),
      onHeader: (header) => {
        drawing = (async () => {
          try {
            jassub = new JASSUB({
              video: el,
              subContent: header,
              availableFonts: { 'liberation sans': defaultFontUrl },
              workerUrl,
              wasmUrl,
              modernWasmUrl,
              wasmWorkerUrl,
              modernWasmWorkerUrl,
              queryFonts: 'local',
            })
            await jassub.ready
            return jassub
          } catch {
            return broken()
          }
        })()
        void drawing.then(started)
      },
      onSegment: (text) => {
        const lines = dialogueLines(text)
        const fresh = lines.filter((line) => !seen.has(line) && !!seen.add(line))
        if (fresh.length) {
          drawing = drawing.then(async (j) => {
            if (!j || gone) return j
            await j.renderer.processData(fresh.join('\n'))
            return j
          }).catch(broken)
        }
        return lines.length
      },
    })
    return () => {
      gone = true
      started(undefined)
      abort.abort()
      void jassub?.destroy().catch(() => {})
    }
  }, [video, segments])
  return null
}
