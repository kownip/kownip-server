// The controls that the full player and the stage (the Watch Party page's screen) share.
import type { CSSProperties } from 'react'
import { CastIcon, MutedIcon, NextEpisodeIcon, PauseIcon, PlayIcon, PrevEpisodeIcon, SkipBackIcon, SkipForwardIcon, VolumeIcon } from '@kow/shared'
import type { EpisodeTarget } from '../upNext'
import { Btn, EpisodeStepBtn } from './controls'
import type { useCast } from './hooks'

/** The last skip: which way, how many taps, the seconds in all, and whether the total is on its way out. */
export interface Hop { dir: -1 | 1; n: number; total: number; done?: boolean }

const totalOf = (hop: Hop) => `${hop.dir < 0 ? '−' : '+'}${hop.total}s`

/** Back, Play or Pause, and Forward in the middle of the picture. The seconds skipped show under the button that skipped. */
export function MidControls({ disabled, pause, seconds, hop, onToggle, onSkip }: {
  disabled: string | false; pause: boolean; seconds: number; hop?: Hop; onToggle: () => void; onSkip: (by: number) => void
}) {
  const taps = (dir: Hop['dir']) => (hop?.dir === dir ? hop.n : 0)
  const way = (dir: Hop['dir']) => (hop?.dir === dir ? dir : undefined)
  return (
    <div className="pl-mid">
      <Btn disabled={disabled} label={`Back ${seconds} seconds`} onClick={() => onSkip(-seconds)}><span key={taps(-1)} className="pl-hop" data-dir={way(-1)}><SkipBackIcon seconds={seconds} /></span></Btn>
      <Btn disabled={disabled} label={pause ? 'Pause' : 'Play'} onClick={onToggle} className="pl-big"><span className="pl-swap" data-icon={pause ? 'pause' : 'play'}><PlayIcon /><PauseIcon /></span></Btn>
      <Btn disabled={disabled} label={`Forward ${seconds} seconds`} onClick={() => onSkip(seconds)}><span key={taps(1)} className="pl-hop" data-dir={way(1)}><SkipForwardIcon seconds={seconds} /></span></Btn>
      {hop && <div className="pl-tally" data-dir={hop.dir} data-done={hop.done || undefined} aria-hidden="true"><span key={hop.n}>{totalOf(hop)}</span></div>}
    </div>
  )
}

/** The seconds skipped, on the side that was tapped: for a skip while the controls are hidden. */
export function SideHop({ hop }: { hop: Hop }) {
  return (
    <div key={hop.dir} className="pl-side-hop" data-dir={hop.dir} data-done={hop.done || undefined} aria-hidden="true">
      <span key={hop.n}>{totalOf(hop)}</span>
    </div>
  )
}

/** The Cast or AirPlay button, while the browser knows a screen to send the video to. */
export function CastButton({ cast, disabled }: { cast: ReturnType<typeof useCast>; disabled: string | false }) {
  if (!cast.can) return null
  return <Btn label={cast.airplay ? 'AirPlay' : 'Cast'} className="pl-cast" disabled={disabled} on={cast.wireless} onClick={cast.open}><CastIcon /></Btn>
}

/** The mute button, and the slider that opens beside it. */
export function VolumeControl({ muted, volume, disabled, ping, onMute, onVolume }: {
  muted: boolean; volume: number; disabled: string | false; ping: number; onMute: () => void; onVolume: (level: number) => void
}) {
  const level = muted ? 0 : volume
  return (
    <div className="pl-vol">
      <Btn label={muted ? 'Unmute' : 'Mute'} disabled={disabled} onClick={onMute} ping={ping}><span className="pl-swap" data-icon={muted ? 'muted' : 'volume'}><VolumeIcon /><MutedIcon /></span></Btn>
      <input type="range" min={0} max={1} step={0.01} aria-label="Volume" disabled={!!disabled} value={level} style={{ '--v': `${level * 100}%` } as CSSProperties}
        onChange={(e) => onVolume(Number(e.target.value))} />
    </div>
  )
}

/** Previous and Next episode. `disabled`: why both are off; without it, each is off where the show has no such episode. */
export function EpisodeNav({ prev, next, disabled, onStep }: {
  prev?: EpisodeTarget; next?: EpisodeTarget; disabled: string | false; onStep: (target: EpisodeTarget | undefined) => void
}) {
  return (
    <>
      <EpisodeStepBtn label={prev ? `Previous episode: ${prev.place} · ${prev.title}` : 'Previous episode'}
        disabled={disabled || (!prev && 'First episode')} target={prev} onClick={() => onStep(prev)}>
        <PrevEpisodeIcon />
      </EpisodeStepBtn>
      <EpisodeStepBtn label={next ? `Next episode: ${next.place} · ${next.title}` : 'Next episode'} className="pl-text pl-next-pill"
        disabled={disabled || (!next && 'Last episode')} target={next} onClick={() => onStep(next)}>
        <NextEpisodeIcon /><span className="pl-next-label">Next</span>
      </EpisodeStepBtn>
    </>
  )
}
