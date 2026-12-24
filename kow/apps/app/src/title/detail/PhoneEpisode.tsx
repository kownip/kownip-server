import { useState, type CSSProperties, type ReactNode, type Ref } from 'react'
import { WatchedIcon, DotsIcon, Drawer, OpenPlayerIcon, PlayIcon, RefreshIcon, SearchIcon, SkeletonBar, SubtitlesIcon, type MenuEntry } from '@kow/shared'
import { sheetStillSrc, thumbSrc } from '../titleImages'
import { useOpenItem } from '../../player/context'
import { ActionRow, LabelledAction, LabelledMenu, PlayLeft, PlayRow } from '../LabelledActions'
import { ReportProblemDialog } from '../ReportProblemDialog'
import { isPartial, resumeAt, type Progress } from '../playback'
import type { Peek } from '../transition'
import { mainFile, useDownload } from '../titleMore'
import { setWatchedLabel } from '../watchedLabel'
import { type AcquisitionActions, type EpisodeActivity } from '../acquisition'
import { PhoneStatus, SearchingPhoneStatus, SearchingStillRing, StillRing, showsStillRing } from '../AcquisitionStatus'
import { SheetAcquisition } from '../EpisodeStatus'
import { EpisodeFacts } from '../EpisodeFacts'
import { SwipeRow, type SwipeChoice, type SwipeChoices, type SwipeHand } from '../SwipeRow'
import { type SwipeAction, type SwipeSlot } from '../swipeActions'
import { type Episode, type EpisodeListItem, type Link, type OwnedEpisode, type Play, type RowMonitor, type Season, airDate, art, episodePlace, isOwned, left, notHereText, share } from './model'
import { useEpisode, useEpisodeSubtitle, useWatchedToggle } from './hooks'
import { episodeMenu, episodeMeta } from './EpisodeRow'
import { subtitleItems } from './MovieMenus'
import { menuGroups } from './episodeSearches'
import './PhoneEpisode.css'

/** What one swipe setting does to an episode, or nothing when it cannot apply (Play on an episode that is not there,
    Search for anyone but an administrator). */
export function episodeSwipe(action: SwipeAction, ep: EpisodeListItem, progress: Progress | null | undefined, act: { start: (at: number | undefined) => void; toggleWatched: () => void; search?: () => void }): SwipeChoice | undefined {
  const owned = isOwned(ep)
  switch (action) {
    case 'play': return owned ? { label: isPartial(progress) ? 'Resume' : 'Play', icon: <PlayIcon filled />, tone: 'accent', run: () => act.start(resumeAt(progress)) } : undefined
    case 'restart': return owned ? { label: 'From start', icon: <RefreshIcon />, tone: 'accent', run: () => act.start(0) } : undefined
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

/** An episode's sheet as it comes in from a card, with what the card shows: the still, the place and the show. The rest is a skeleton,
    and `EpisodeSheet` takes its place. */
export function EpisodeSheetOpening({ peek, onRest, onClose }: { peek: Peek; onRest: (resting: boolean) => void; onClose: () => void }) {
  return (
    <Drawer variant="bottom" head="float" title={`${peek.title} ${peek.place ?? ''}`.trim()} onRest={onRest} onClose={onClose} className="td-sheet">
      <div className="td-sheet-hero" data-drawer-grab>
        <div className="td-sheet-still" aria-hidden="true" style={{ background: art(peek.episode!, peek.poster) }} />
        <div className="td-sheet-copy">
          <p className="td-sheet-place" aria-hidden="true">{peek.place}</p>
          <SkeletonBar width="62%" className="td-sheet-title" />
          <SkeletonBar width="38%" className="td-sheet-meta" />
        </div>
      </div>
      <PlayRow><SkeletonBar className="td-sheet-play-sk" /></PlayRow>
    </Drawer>
  )
}

/** The bottom sheet for one episode, tall (just under the top inset): the phone's episode details. Each fact appears
    once: the still at the top, running to the sheet's edge and fading out, with the season and episode, the title,
    "date · length" and the only progress bar over its foot, then Play or "Resume · time left"
    (the only time left), round actions (From start when part watched, Watched, Subtitles, More:
    the rest of the wide screen's "…" menu), the overview (four lines, a tap opens the rest), then the credits, the file
    and the links. Playing closes the sheet first, so the player is not under it. */
export function EpisodeSheet({ ep, season, links, progress, eyebrow, play, onClose, rememberReturn, adminEntries = [], onDelete, acq, admin = false, actions, onChoose, enter }: {
  /** False: the sheet is in place at once (it takes the place of the one that came in). */
  enter?: boolean
  ep: EpisodeListItem; season: Season; links: (episode?: Episode) => Link[]; progress?: Progress | null; eyebrow: string; play: Play; onClose: () => void; rememberReturn?: () => void
  /** An administrator's searches, and Intro and credits for an episode held: in More, or as round actions for an episode not held. */
  adminEntries?: MenuEntry[]
  /** An administrator's Delete of the episode's file, last in More. */
  onDelete?: () => void
  /** What moss does to fetch the episode, while it is not held: the status pill, the actions and a short summary. */
  acq?: EpisodeActivity | null; admin?: boolean; actions?: AcquisitionActions; onChoose?: () => void
}) {
  const owned = isOwned(ep)
  const title = ep.title || `Episode ${ep.number}`
  const key = owned ? ep.id : `${ep.season_number}-${ep.number}`
  const [open, setOpen] = useState(false)
  const full = useEpisode(ep.id)
  const overview = ep.overview && (
    <button type="button" className="td-sheet-d" data-open={open || undefined} aria-expanded={open} onClick={() => setOpen(!open)}><span>{ep.overview}</span></button>
  )
  return (
    <Drawer variant="bottom" head="float" enter={enter} title={episodePlace(season, ep.number)} onClose={onClose} className="td-sheet">
      <div className="td-sheet-hero" data-drawer-grab>
        <div className="td-sheet-still" aria-hidden="true" style={{ background: art(key, sheetStillSrc(ep.still_url ?? ep.thumb_url)) }} />
        <div className="td-sheet-copy">
          <p className="td-sheet-place" aria-hidden="true">{episodePlace(season, ep.number)}</p>
          <h3 className="td-sheet-title">{title}</h3>
          <p className="td-sheet-meta">{episodeMeta(ep, owned)}</p>
        </div>
      </div>
      {owned
        ? <SheetActions ep={ep} progress={progress} title={title} eyebrow={eyebrow} play={play} onClose={onClose} rememberReturn={rememberReturn} overview={overview} adminEntries={adminEntries} onDelete={onDelete} />
        : acq && actions
        ? <>
            <SheetAcquisition a={acq} title={`${episodePlace(season, ep.number)} · ${title}`} admin={admin} actions={actions} onChoose={onChoose} searches={adminEntries} />
            {overview}
          </>
        : <>
            {adminEntries.length > 0 && (
              <ActionRow label="Episode actions">
                {adminEntries.flatMap((entry) => (typeof entry === 'object' && 'onSelect' in entry
                  ? [<LabelledAction key={entry.key ?? entry.label} label={entry.disabled ? entry.label : entry.label.replace(/ Search…?$/, '')} name={entry.label.replace('…', '')} icon={entry.icon} busy={entry.disabled} onClick={entry.onSelect} />]
                  : []))}
              </ActionRow>
            )}
            {overview}
          </>}
      <EpisodeFacts credits={full.data} pending={!!ep.id && full.isPending} file={owned ? mainFile(ep.files) : undefined} links={links(full.data)} />
    </Drawer>
  )
}

function SheetActions({ ep, progress, title, eyebrow, play, onClose, rememberReturn, overview, adminEntries, onDelete }: {
  ep: OwnedEpisode; progress?: Progress | null; title: string; eyebrow: string; play: Play; onClose: () => void; rememberReturn?: () => void; overview: ReactNode; adminEntries: MenuEntry[]; onDelete?: () => void
}) {
  const download = useDownload()
  const toggleWatched = useWatchedToggle()
  const { choices, subtitle, selectSubtitle } = useEpisodeSubtitle(ep, true)
  const inPlayer = useOpenItem() === ep.id // open in the player already: Play would not start it again
  const partial = isPartial(progress) && !inPlayer
  const watched = !!progress?.watched
  const start = (at: number | undefined) => { onClose(); play(ep.id, at, title, eyebrow, rememberReturn) }
  const [reporting, setReporting] = useState(false)
  const entries = episodeMenu({
    watched,
    playFromStart: () => start(0),
    toggleWatched: () => toggleWatched(ep.id, progress, (ep.runtime_s ?? 0) * 1000, ep.series_id),
    onDetails: () => {},
    download: download(mainFile(ep.files)),
    onReport: () => setReporting(true),
    onDelete,
  }).flatMap((entry) => (entry !== 'separator' && 'onSelect' in entry && entry.label !== 'Details' ? [entry] : []))
  // Play from beginning (part watched only), Watched and Subtitles are round actions; the rest of the
  // menu is behind More.
  const [fromStart, markWatched, ...more] = entries
  const active = choices.find((c) => c.number === subtitle)
  return (
    <>
      <PlayRow>
        <button type="button" className="btn primary td-sheet-play" data-autofocus onClick={() => start(resumeAt(progress))}>
          {inPlayer ? <OpenPlayerIcon /> : <PlayIcon filled />}{inPlayer ? 'Open player' : partial && progress ? <><span className="td-play-label">Resume</span>{' '}<PlayLeft share={share(progress)} left={left(progress)} /></> : 'Play'}
        </button>
      </PlayRow>
      <ActionRow label="Episode actions">
        {partial && <LabelledAction label="From start" name={fromStart!.label} icon={<RefreshIcon />} onClick={fromStart!.onSelect} />}
        <LabelledAction label={setWatchedLabel(watched)} name={markWatched!.label} icon={<WatchedIcon on={watched} />} pressed={watched} onClick={markWatched!.onSelect} />
        <LabelledMenu label="Subtitles" selection="single" items={subtitleItems(choices, subtitle, selectSubtitle)} triggerLabel={`Subtitles: ${active?.label ?? 'Off'}`} icon={<SubtitlesIcon />} />
        <LabelledMenu label="More" menuLabel="More for this episode" items={menuGroups(partial ? [] : [fromStart!], adminEntries, more)} icon={<DotsIcon />} />
      </ActionRow>
      {overview}
      {reporting && <ReportProblemDialog kind="episode" id={ep.id} name={`${eyebrow} · ${title}`} onClose={() => setReporting(false)} />}
    </>
  )
}
