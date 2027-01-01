import { useState, type PointerEvent as ReactPointerEvent } from 'react'
import { CloseIcon, NextEpisodeIcon, useCountdown } from '@kow/shared'
import { episodeLabel, type EpisodeTarget, type NextUp, type SkippedEpisode } from './upNext'
import { EpisodeHoverCard } from './host/controls'
import '../watch-party/PlayerWatchParty.css' // the prompt sheet (`pl-prompt`) and up-next pill (`pl-upnext`), shared with the room's prompts

/** The countdown before the next episode starts by itself, in seconds. Same as in a Watch Party room. */
export const UP_NEXT_SECS = 10

/** Bottom-right countdown-fill pill shared by solo playback and Watch Party rooms. Hovering reveals the target episode card. */
export function UpNextPill({ secs, totalSecs = UP_NEXT_SECS, target, title, label = 'Next Episode', note, disabled, onPlay, onCancel }: {
  /** Seconds left before the next episode starts by itself; undefined when it waits for the viewer. */
  secs: number | undefined
  totalSecs?: number
  target?: EpisodeTarget
  title?: string
  /** The pill's text: "Next episode", or "Up next" for a room's next title that can be any title. */
  label?: string
  note?: string
  disabled?: string | false
  onPlay: () => void
  onCancel: () => void
}) {
  const [hover, setHover] = useState(false)
  const fill = secs === undefined ? 0 : totalSecs > 0 ? Math.max(0, Math.min(1, (totalSecs - secs) / totalSecs)) : 1
  const hoverTitle = target?.title ?? title
  const onEnter = (e: ReactPointerEvent<HTMLSpanElement>) => {
    if (e.pointerType !== 'touch' && hoverTitle) setHover(true)
  }
  return (
    <div className="pl-upnext" role="alertdialog" aria-label="Up Next">
      {note && <p className="kow-glass kow-glass--toast pl-upnext-note" data-material="toast">{note}</p>}
      <div className="pl-upnext-row">
        <button type="button" className="kow-glass kow-glass--control pl-btn pl-upnext-cancel" data-material="control"
          aria-label="Cancel" title={disabled || 'Cancel'} disabled={!!disabled} onClick={onCancel}>
          <CloseIcon />
        </button>
        <span className="pl-ep-wrap" onPointerEnter={onEnter} onPointerLeave={() => setHover(false)}>
          <button type="button" className="kow-glass kow-glass--control pl-btn pl-text pl-upnext-pill" data-material="control"
            aria-label="Play Now" title={disabled || (hover ? undefined : hoverTitle) || undefined} disabled={!!disabled}
            onClick={() => { setHover(false); onPlay() }}>
            <span className="pl-upnext-fill" aria-hidden="true" style={{ transform: `scaleX(${fill})` }} />
            <span className="pl-upnext-content">
              <NextEpisodeIcon />
              <span className="pl-upnext-label">{label}</span>
              {secs !== undefined && <span className="pl-upnext-secs">{secs} s</span>}
            </span>
          </button>
          {hover && hoverTitle && (
            <EpisodeHoverCard placeLong={target?.placeLong ?? 'Up Next'} title={hoverTitle} thumbUrl={target?.thumbUrl} />
          )}
        </span>
      </div>
    </div>
  )
}

/** Shown when an episode ends outside a Watch Party room: the next one starts after the countdown, or at once on Play now.
    With `auto` false (Play next episode is off) there is no countdown: the prompt waits for the viewer. */
export function UpNextPrompt({ next, target, auto = true, onPlay, onCancel }: { next: NextUp; target?: EpisodeTarget; auto?: boolean; onPlay: () => void; onCancel: () => void }) {
  // The first answer counts, the countdown's or the person's: the prompt can stay a moment after it.
  const [answered, setAnswered] = useState(false)
  const answer = (act: () => void) => { if (!answered) { setAnswered(true); act() } }
  const secs = useCountdown(UP_NEXT_SECS, () => answer(onPlay), auto && !answered)
  return (
    <UpNextPill secs={auto ? secs : undefined} target={target} title={next.title} note={next.note}
      onPlay={() => answer(onPlay)} onCancel={() => answer(onCancel)} />
  )
}

/** Shown when an episode ends, no later one has a file, and the library lists one that has none. There is nothing to start, so no countdown. */
export function MissingNextPrompt({ episode, onClose }: { episode: SkippedEpisode; onClose: () => void }) {
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Next Episode">
      <p>The next episode, {episodeLabel(episode)}, is not in your library.</p>
      <div className="pl-prompt-row">
        <button type="button" className="btn" onClick={onClose}>Close</button>
      </div>
    </div>
  )
}
