import { useState, type CSSProperties, type ReactNode, type Ref } from 'react'
import { WatchedIcon, DotsIcon, Drawer, OpenPlayerIcon, PlayIcon, RefreshIcon, SearchIcon, SkeletonBar, SubtitlesIcon, type MenuEntry } from '@kow/shared'
import { heroSrc, pageStillSrc, thumbSrc } from '../titleImages'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { episodeAddress } from '../askedEpisode'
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

/** The top of an episode's page: the still across the whole width melts into the page, and the place, the title and the facts stand on its foot.
    The colours of the still go on behind the page (`td-wash`). `missing`: the episode is not on the server, so its picture is grey. */
function EpisodeHero({ still, missing = false, place, children }: { still: string; missing?: boolean; place?: string; children: ReactNode }) {
  return (
    <>
      <div className="td-wash" aria-hidden="true"><div className="td-wash-img" data-missing={missing || undefined} style={{ background: still }} /></div>
      <div className="td-sheet-hero">
        <div className="td-sheet-still" aria-hidden="true" data-missing={missing || undefined} style={{ background: still }} />
        <div className="td-sheet-copy">
          <p className="td-sheet-place" aria-hidden="true">{place}</p>
          {children}
        </div>
      </div>
    </>
  )
}

/** An episode's page as it comes in from a card, with what the card shows: the still, the place, and Play when the card knows where it
    starts. The rest is a skeleton, and `EpisodeSheet` takes its place. */
export function EpisodeSheetOpening({ peek, onRest, onClose }: { peek: Peek; onRest: (resting: boolean) => void; onClose: () => void }) {
  const start = useRoomPlay()
  const { resume } = peek
  return (
    <Drawer variant="page" head="float" title={`${peek.title} ${peek.place ?? ''}`.trim()} address={episodeAddress(peek.id, peek.episode!)} onRest={onRest} onClose={onClose} className="td-sheet">
      <EpisodeHero still={art(peek.episode!, peek.poster)} place={peek.place}>
        <SkeletonBar width="62%" className="td-sheet-title" />
        <SkeletonBar width="38%" className="td-sheet-meta" />
      </EpisodeHero>
      <PlayRow>
        {resume
          ? <button type="button" className="btn primary td-sheet-play" data-autofocus onClick={() => { onClose(); start({ id: peek.episode!, title: peek.title, sub: peek.place, startMs: resume.at || undefined }) }}>
              <PlayIcon filled />{resume.at > 0 ? <><span className="td-play-label">Resume</span>{' '}<PlayLeft share={resume.share} left={resume.left} /></> : 'Play'}
            </button>
          : <SkeletonBar className="td-sheet-play-sk" />}
      </PlayRow>
    </Drawer>
  )
}

/** The page of one episode on a touch screen: it comes in from the right over the title, and Back or a swipe to the right leads there again.
    Each fact appears once: the still with the season and episode, the title and "date · length" on its foot, then Play or
    "Resume · time left" (with the only progress bar), round actions (From start when part watched, Watched, Subtitles, More:
    the rest of the wide screen's "…" menu), the whole overview, then the credits, the file and the links. Playing closes the page
    first, so the player is not under it. */
export function EpisodeSheet({ ep, season, links, progress, eyebrow, play, onClose, rememberReturn, adminEntries = [], onDelete, acq, admin = false, actions, onChoose, enter, address, backdrop }: {
  /** False: the page is in place at once (it takes the place of the one that came in, or the app was loaded on it). */
  enter?: boolean
  /** What the address bar shows while it is open, and the series' backdrop for a missing episode that has no still. */
  address?: string; backdrop?: string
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
  const full = useEpisode(ep.id)
  const overview = ep.overview && <p className="td-sheet-d">{ep.overview}</p>
  const still = ep.still_url ?? ep.thumb_url
  return (
    <Drawer variant="page" head="float" enter={enter} address={address} title={episodePlace(season, ep.number)} onClose={onClose} className="td-sheet">
      <EpisodeHero still={art(key, still || owned ? pageStillSrc(still) : heroSrc(backdrop))} missing={!owned} place={episodePlace(season, ep.number)}>
        <h3 className="td-sheet-title">{title}</h3>
        <p className="td-sheet-meta">{episodeMeta(ep, owned)}</p>
      </EpisodeHero>
      {owned
        ? <SheetActions ep={ep} progress={progress} title={title} eyebrow={eyebrow} play={play} onClose={onClose} rememberReturn={rememberReturn} overview={overview} adminEntries={adminEntries} onDelete={onDelete} />
        : acq && actions
        ? <>
            <SheetAcquisition a={acq} title={`${episodePlace(season, ep.number)} · ${title}`} admin={admin} actions={actions} onChoose={onChoose} searches={adminEntries} />
            {overview}
          </>
        : <>
            {adminEntries.length > 0 && (
              <ActionRow label="Episode Actions">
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
          {inPlayer ? <OpenPlayerIcon /> : <PlayIcon filled />}{inPlayer ? 'Open Player' : partial && progress ? <><span className="td-play-label">Resume</span>{' '}<PlayLeft share={share(progress)} left={left(progress)} /></> : 'Play'}
        </button>
      </PlayRow>
      <ActionRow label="Episode Actions">
        {partial && <LabelledAction label="From Start" name={fromStart!.label} icon={<RefreshIcon />} onClick={fromStart!.onSelect} />}
        <LabelledAction label={setWatchedLabel(watched)} name={markWatched!.label} icon={<WatchedIcon on={watched} />} pressed={watched} onClick={markWatched!.onSelect} />
        <LabelledMenu label="Subtitles" selection="single" items={subtitleItems(choices, subtitle, selectSubtitle)} triggerLabel={`Subtitles: ${active?.label ?? 'Off'}`} icon={<SubtitlesIcon />} />
        <LabelledMenu label="More" menuLabel="More for This Episode" items={menuGroups(partial ? [] : [fromStart!], adminEntries, more)} icon={<DotsIcon />} />
      </ActionRow>
      {overview}
      {reporting && <ReportProblemDialog kind="episode" id={ep.id} name={`${eyebrow} · ${title}`} onClose={() => setReporting(false)} />}
    </>
  )
}
