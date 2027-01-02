// The large button of a title and of an episode: the one thing to do now, or how far its way to the library is. It is coloured glass: the
// picture shows through a little. A download fills it from its leading side, and the words are dark on the full part.
import type { CSSProperties, MouseEvent, ReactNode } from 'react'
import { CheckIcon, ClockIcon, OpenPlayerIcon, PlayIcon, SearchIcon, SlidersIcon, Spinner, WarningIcon } from '@kow/shared'
import { activityLabel, barMode, etaLine, type EpisodeActivity } from '../acquisition'
import './LargeButton.css'

type Press = (e: MouseEvent<HTMLButtonElement>) => void

export interface Large {
  /** What it stands for. Other words of the same kind (the percent) change without a movement. */
  kind: string
  label: string
  /** A few words after the label: the time left. */
  aside?: string
  icon?: ReactNode
  /** White: something to press. Else the accent: it is on its way. */
  white?: boolean
  /** 0 to 1: how much of it is filled. Undefined: it is not a progress. */
  fill?: number
  /** Its place is kept, unseen, until it is known what it is. */
  waits?: boolean
  disabled?: boolean
  /** It was asked for just now: one light goes over it. */
  sweep?: boolean
  opensDialog?: boolean
  onPress?: Press
}

/** "Play", "Resume S1·E4" or "Open Player", and the time left. */
export const playButton = ({ label, aside, inPlayer, onPress }: { label: string; aside?: string; inPlayer: boolean; onPress: () => void }): Large =>
  ({ kind: 'play', label: inPlayer ? 'Open Player' : label, aside, icon: inPlayer ? <OpenPlayerIcon /> : <PlayIcon filled />, white: true, onPress })

/** What moss does to fetch the title or the episode. */
export function arrivalButton(a: EpisodeActivity, onPress: Press, opensDialog: boolean): Large {
  const wrong = a.kind === 'stalled' || a.kind === 'failed' || a.kind === 'import_failed'
  const fill = barMode(a) === 'progress' ? a.progress : undefined
  const waits = a.kind === 'requested' || a.kind === 'not_found' || a.kind === 'queued' || a.turnWait
  return {
    kind: a.kind, label: activityLabel(a), aside: a.kind === 'downloading' || a.kind === 'verifying' ? etaLine(a) || undefined : undefined,
    icon: wrong ? <WarningIcon /> : waits ? <ClockIcon /> : fill === undefined ? <Spinner /> : undefined,
    fill, onPress, opensDialog,
  }
}

export const requestButton = (onPress: () => void, disabled: boolean): Large => ({ kind: 'request', label: 'Request', white: true, disabled, onPress })
export const requestingButton: Large = { kind: 'requesting', label: 'Requesting…', icon: <Spinner />, white: true, disabled: true }
export const requestedButton = (sweep: boolean): Large => ({ kind: 'requested', label: 'Requested', icon: <CheckIcon />, disabled: true, sweep })
export const requestMoreButton = (onPress: () => void): Large => ({ kind: 'more', label: 'Request More…', icon: <SlidersIcon />, white: true, opensDialog: true, onPress })
export const waitingButton: Large = { kind: 'waits', label: 'Play', waits: true }
/** An administrator's search for an episode that is not here. */
export const searchButton = (label: string, busy: boolean, onPress: () => void): Large => ({ kind: busy ? 'searching' : 'search', label: busy ? 'Searching' : label, icon: busy ? <Spinner /> : <SearchIcon />, white: true, disabled: busy, onPress })

export function LargeButton({ large, takesFocus }: { large: Large; /** It has the focus when its page opens. */ takesFocus?: boolean }) {
  const { kind, label, aside, icon, white, fill, waits, disabled, sweep, opensDialog, onPress } = large
  const off = disabled || waits || !onPress
  // Keyed by what it stands for, so that new words rise out of the old ones, and a new percent does not.
  const words = <>{icon}<span>{label}</span>{aside && <>{' '}<span className="big-aside">{aside}</span></>}</>
  return (
    <button type="button" className="big" data-tone={white ? 'white' : undefined} data-fills={fill === undefined ? undefined : ''} data-waits={waits || undefined} data-sweep={sweep || undefined}
      data-autofocus={takesFocus || undefined} style={fill === undefined ? undefined : { '--big-fill': `${Math.round(fill * 1000) / 10}%` } as CSSProperties}
      aria-disabled={off || undefined} aria-hidden={waits} aria-haspopup={opensDialog ? 'dialog' : undefined} onClick={off ? undefined : onPress}>
      <span key={kind} className="big-words">{words}</span>
      {fill !== undefined && <span className="big-full" aria-hidden="true"><span className="big-words">{words}</span></span>}
    </button>
  )
}
