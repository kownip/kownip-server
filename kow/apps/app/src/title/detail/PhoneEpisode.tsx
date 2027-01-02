import type { CSSProperties, Ref } from 'react'
import { WatchedIcon, PlayIcon, RefreshIcon, SearchIcon } from '@kow/shared'
import { thumbSrc } from '../titleImages'
import { isPartial, resumeAt, type Progress } from '../playback'
import { setWatchedLabel } from '../watchedLabel'
import { type EpisodeActivity } from '../acquisition'
import { PhoneStatus, SearchingPhoneStatus, SearchingStillRing, StillRing, showsStillRing } from '../AcquisitionStatus'
import { SwipeRow, type SwipeChoice, type SwipeChoices, type SwipeHand } from '../SwipeRow'
import { type SwipeAction, type SwipeSlot } from '../swipeActions'
import { type EpisodeListItem, type RowMonitor, airDate, art, isOwned, notHereText } from './model'
import './PhoneEpisode.css'

/** What one swipe setting does to an episode, or nothing when it cannot apply (Play on an episode that is not there,
    Search for anyone but an administrator). */
export function episodeSwipe(action: SwipeAction, ep: EpisodeListItem, progress: Progress | null | undefined, act: { start: (at: number | undefined) => void; toggleWatched: () => void; search?: () => void }): SwipeChoice | undefined {
  const owned = isOwned(ep)
  switch (action) {
    case 'play': return owned ? { label: isPartial(progress) ? 'Resume' : 'Play', icon: <PlayIcon filled />, tone: 'accent', run: () => act.start(resumeAt(progress)) } : undefined
    case 'restart': return owned ? { label: 'From Start', icon: <RefreshIcon />, tone: 'accent', run: () => act.start(0) } : undefined
    case 'watched': return owned ? { label: setWatchedLabel(!!progress?.watched), icon: <WatchedIcon on={!!progress?.watched} />, tone: 'positive', run: act.toggleWatched } : undefined
    case 'search': return act.search && { label: 'Search', icon: <SearchIcon />, tone: 'warning', run: act.search }
    case 'none': return undefined
  }
}

export const SWIPE_KEYS: Record<SwipeSlot, keyof SwipeChoices> = { 'left-short': 'leftShort', 'left-long': 'leftLong', 'right-short': 'rightShort', 'right-long': 'rightLong' }

/** One line per episode at phone width: the still on the left (badge, progress, watched mark), then the title, the air
    date and two lines of the overview. The whole row opens the episode's sheet; a swipe runs the actions set in
    Preferences (SwipeRow). */
export function PhoneEpisodeRow({ ep, progress, onOpen, monitor, swipes = {}, hand, acq, searching = false, justAdded }: {
  ep: EpisodeListItem; progress?: Progress | null; onOpen: () => void; monitor?: RowMonitor; swipes?: SwipeChoices
  /** Swipes the row by itself (the preview in Preferences). */
  hand?: Ref<SwipeHand>
  /** What moss does to fetch (or upgrade) the episode: a status line with a bar, and a ring on the still while it downloads. */
  acq?: EpisodeActivity | null; justAdded?: boolean
  /** The episode's Search runs: a Searching line, and a turning arc on the still. */
  searching?: boolean
}) {
  const owned = isOwned(ep)
  const partial = owned && isPartial(progress)
  const watched = owned && !!progress?.watched
  const aired = airDate(ep.air_date)
  const status = notHereText(ep, monitor)
  const key = owned ? ep.id : `${ep.season_number}-${ep.number}`
  const still = art(key, thumbSrc(ep.thumb_url))
  return (
    <SwipeRow className={`td-pep${owned ? '' : ' is-missing'}${watched ? ' is-watched' : ''}${monitor?.unmonitored ? ' is-unmonitored' : ''}`} data-ep={key} choices={swipes} hand={hand}>
      <button type="button" className="td-pep-btn" aria-haspopup="dialog" onClick={onOpen}>
        <span className="td-pep-th" data-material="tile" style={{ background: still, '--pep-still': still } as CSSProperties}>
          <span className="td-pep-badge">E{ep.number}</span>
          {watched && <span className="td-pep-done" role="img" aria-label="Watched"><WatchedIcon on /></span>}
          {partial && <i className="td-prog"><i style={{ width: `${(progress.position_ms / progress.duration_ms) * 100}%` }} /></i>}
          {acq && !owned && showsStillRing(acq) && <StillRing a={acq} />}
          {searching && !acq && <SearchingStillRing />}
        </span>
        <span className="td-pep-txt">
          <b>{ep.title || `Episode ${ep.number}`}</b>
          {acq ? <PhoneStatus a={acq} />
            : searching ? <SearchingPhoneStatus />
            : (owned ? aired : status) && <span className="td-pep-date">{owned ? aired : status}{justAdded && owned && <span className="acq-added"> · Added just now</span>}</span>}
          {ep.overview && <span className="td-pep-d">{ep.overview}</span>}
        </span>
      </button>
    </SwipeRow>
  )
}
