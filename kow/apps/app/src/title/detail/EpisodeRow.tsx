import { useState, type MouseEvent } from 'react'
import { WatchedIcon, DotsIcon, DownloadIcon, InfoIcon, Menu, PlayIcon, RefreshIcon, TrashIcon, WarningIcon, scrollBehavior, type MenuEntry } from '@kow/shared'
import { ReportProblemDialog } from '../ReportProblemDialog'
import { thumbSrc } from '../titleImages'
import { isPartial, resumeAt, type Progress } from '../playback'
import { needsTranscode, specLine, subtitleChoices } from '../specs'
import { mainFile, useDownload } from '../titleMore'
import { setWatchedLabel } from '../watchedLabel'
import { type AcquisitionActions, type EpisodeActivity } from '../acquisition'
import { RowAcquisition, SearchingButton, SearchingLane, StatusLane, StatusPill } from '../AcquisitionStatus'
import { useEpisodeStatus } from '../EpisodeStatus'
import { withSeparator } from './episodeSearches'
import { type EpisodeListItem, type OwnedEpisode, type Play, type RowMonitor, airDate, art, left, minutes, notHereText } from './model'
import { useEpisodeSubtitle, useFoldedLabels, useWatchedToggle } from './hooks'
import { IconBtn, PlayBtn } from './pieces'
import { SubtitleMenu } from './MovieMenus'

/** The episode's "…" menu on a wide screen: Play from beginning and Set Watched or Unwatched, then an administrator's
    entries, then the status of an upgrade on the way and its actions, then Details, Download and Report a problem, and
    an administrator's Delete last. It holds every action of the selected row. The phone's episode sheet lists the same
    actions, except Details: the sheet shows the details itself. */
export function episodeMenu({ watched, play, playFromStart, toggleWatched, onDetails, download, onReport, adminEntries = [], status = [], onDelete }: { watched: boolean;
  /** Play (Resume for a started episode) at the top, for a row with no Play button of its own (the table). Play from
      beginning then shows only for a started episode, where it does something else. */
  play?: { resume: boolean; onSelect: () => void }; playFromStart: () => void; toggleWatched: () => void; onDetails: () => void; /** Left out when the episode has no file. */ download?: () => void; onReport: () => void; /** An administrator's searches, and Intro and credits. */ adminEntries?: MenuEntry[]
  /** Status and the actions of an upgrade on the way. */ status?: MenuEntry[]
  /** An administrator's Delete of the episode's file; left out for anyone else and for an episode with no file. */ onDelete?: () => void }): MenuEntry[] {
  return [
    ...(play ? [{ label: play.resume ? 'Resume' : 'Play', icon: <PlayIcon />, onSelect: play.onSelect }] : []),
    ...(!play || play.resume ? [{ label: 'Play From Beginning', icon: <RefreshIcon />, onSelect: playFromStart }] : []),
    { label: setWatchedLabel(watched), icon: <WatchedIcon on={watched} />, onSelect: toggleWatched },
    ...withSeparator(adminEntries),
    ...withSeparator(status),
    'separator',
    { label: 'Details', icon: <InfoIcon />, onSelect: onDetails },
    ...(download ? [{ label: 'Download', icon: <DownloadIcon />, onSelect: download }] : []),
    { label: 'Report a Problem', icon: <WarningIcon />, onSelect: onReport },
    ...(onDelete ? ['separator' as const, { label: 'Delete', icon: <TrashIcon />, tone: 'danger' as const, onSelect: onDelete }] : []),
  ]
}

/** The keys held during a click: shift and cmd or ctrl mark several episodes. */
export type ClickMods = { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }

export function EpisodeRow({ ep, progress, eyebrow, selected, marked = false, onSelect, onFocus, play, onDetails, rememberReturn, monitor, adminEntries = [], onDelete, searching = false, acq, admin = false, actions, justAdded }: {
  ep: OwnedEpisode; progress: Progress | null | undefined; /** The series and the episode's place in it, for the player's loading screen. */ eyebrow: string; selected: boolean; /** Marked for an action on several episodes. */ marked?: boolean; onSelect: (ev: ClickMods) => void; play: Play
  onDetails: () => void; onFocus: () => void; rememberReturn: () => void; monitor?: RowMonitor
  /** An administrator's searches and Intro and credits, in the "…" menu above Details and Download. */
  adminEntries?: MenuEntry[]
  /** An administrator's Delete, last in the menu. */
  onDelete?: () => void
  /** The episode's Search runs: the row shows a Searching lane. */
  searching?: boolean
  /** A grab that replaces the file (an upgrade): the lane on the unselected row, a status pill on the selected one. */
  acq?: EpisodeActivity | null; admin?: boolean; actions: AcquisitionActions
  /** Added to the library while the page was open. */
  justAdded?: boolean
}) {
  const download = useDownload()
  const toggleWatched = useWatchedToggle()
  const file = mainFile(ep.files)
  const { subtitle, selectSubtitle } = useEpisodeSubtitle(ep, selected)
  const label = ep.title || `episode ${ep.number}`
  // The player names an episode by its title (its number when it has none), under the series and the place in it.
  const playEp = (from: number | undefined) => play(ep.id, from, ep.title || `Episode ${ep.number}`, eyebrow)
  const partial = isPartial(progress)
  const watched = !!progress?.watched
  const durationMs = (ep.runtime_s ?? 0) * 1000
  const from = resumeAt(progress)
  const thumb = thumbSrc(ep.thumb_url)
  const acts = useFoldedLabels(selected, `${partial ? left(progress) : ''}|${subtitle ?? ''}`)
  const [reporting, setReporting] = useState(false)
  const status = useEpisodeStatus({ a: acq, admin, actions, title: `${eyebrow} · ${ep.title || `Episode ${ep.number}`}` })
  const entries = episodeMenu({ watched, playFromStart: () => playEp(0), toggleWatched: () => toggleWatched(ep.id, progress, durationMs, ep.series_id), onDetails, download: download(file), onReport: () => setReporting(true), adminEntries, status: status.menu, onDelete })
  return (
    <li id={`episode-${ep.id}`} className={`td-ep${selected ? ' is-sel' : ''}${marked ? ' is-marked' : ''}${watched ? ' is-watched' : ''}${monitor?.unmonitored ? ' is-unmonitored' : ''}${acq ? ' has-acq' : ''}`} data-ep={ep.id} data-episode-playable={ep.playable || undefined}>
      <span className="td-n">{ep.number}</span>
      {/* The picture selects the episode like the rest of the row; only the play button in its middle plays. */}
      {/* eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-static-element-interactions -- the title button beside it is the keyboard way to select */}
      <div className="td-th" data-press="parent" data-material="tile" style={{ background: art(ep.id, thumb) }} onClick={onSelect}>
        {/* The number on the still, for the narrow layout, which has no number column (as the phone rows). */}
        <span className="td-th-n" aria-hidden="true">E{ep.number}</span>
        {partial && <i className="td-prog"><i style={{ width: `${(progress.position_ms / progress.duration_ms) * 100}%` }} /></i>}
        <button type="button" className="td-disc" data-material="control" aria-label={`Play ${label}`} onClick={(e) => { e.stopPropagation(); playEp(from) }}><PlayIcon filled /></button>
      </div>
      <div className="td-txt">
        <button type="button" className="td-pick" aria-expanded={selected} onMouseDown={holdOnTitle} onClick={(event) => titleClick(event, onSelect, onDetails)} onFocus={onFocus} onKeyDown={(event) => {
          if (event.key === ' ' && selected) {
            event.preventDefault()
            onDetails()
            return
          }
          if (event.key !== 'Enter' || !ep.playable) return
          event.preventDefault()
          play(ep.id, from, ep.title || `Episode ${ep.number}`, eyebrow, rememberReturn)
        }}>
          {airDate(ep.air_date) && <span className="td-eyebrow">Aired {airDate(ep.air_date)}</span>}
          <b className="td-title">{ep.title || `Episode ${ep.number}`}</b>
          {ep.overview && <span className="td-d">{ep.overview}</span>}
        </button>
        <div className="td-more" inert={!selected}>
          <div className="td-more-in">
            <div className="td-acts" ref={acts}>
              <PlayBtn label={partial ? 'Continue' : 'Play'} progress={progress} onClick={() => playEp(from)} />
              <span className="td-grp">
                <IconBtn label="Play From Beginning" onClick={() => playEp(0)}><RefreshIcon /></IconBtn>
                <IconBtn label={setWatchedLabel(watched)} pressed={watched} onClick={() => toggleWatched(ep.id, progress, durationMs, ep.series_id)}><WatchedIcon on={watched} /></IconBtn>
              </span>
              {status.active && <StatusPill a={status.active} onOpen={status.onStatus} compact />}
              <span className="td-end"><SubtitleMenu choices={subtitleChoices(file)} current={subtitle} onPick={selectSubtitle} /></span>
            </div>
            <div className="td-foot"><p className="td-specs">{specLine(file) || ' '}{needsTranscode(file) && <span className="td-transcode" title="This browser cannot play the file as it is, so kownip converts it while you watch. It starts a little slower and uses the server's CPU."> · Transcodes to play</span>}</p></div>
          </div>
        </div>
      </div>
      {acq && !selected
        ? <span className="td-m acq-m"><StatusLane a={acq} /></span>
        : searching && !acq ? <span className="td-m acq-m"><SearchingLane /></span>
        : <span className="td-m">{minutes(ep.runtime_s)}{partial ? <em>{left(progress)}</em> : justAdded && <em className="acq-added">Added just now</em>}</span>}
      <Menu label={`Actions for ${label}`} items={entries} triggerClassName="td-kebab quiet" triggerMaterial="control" triggerLabel={`Actions for ${label}`}><DotsIcon /></Menu>
      {status.dialogs}
      {reporting && <ReportProblemDialog kind="episode" id={ep.id} name={`${eyebrow} · ${ep.title || `Episode ${ep.number}`}`} onClose={() => setReporting(false)} />}
    </li>
  )
}

/** The line under an episode's title in the details: the air date and length, then "Not downloaded" for a guide
    episode that has aired, or "Airs <date>" for one that has not. */
export function episodeMeta(ep: EpisodeListItem, owned: boolean): string {
  const aired = airDate(ep.air_date)
  const parts = ep.availability === 'unaired'
    ? [aired ? `Airs ${aired}` : 'Not Aired Yet', minutes(ep.runtime_s)]
    : [aired, minutes(ep.runtime_s), owned ? '' : 'Not Downloaded']
  return parts.filter(Boolean).join(' · ')
}

/** An episode the server does not hold, from the provider's guide: greyed, with nothing to play, but selectable like
    the others so its description and status can be read. */
export function MissingRow({ ep, eyebrow, selected, marked = false, onSelect, onFocus, onDetails, monitor, searches = [], searching = false, acq, admin = false, actions, onChoose }: {
  ep: EpisodeListItem; /** The series and the episode's place in it, for the status dialog's title. */ eyebrow: string
  selected: boolean; marked?: boolean; onSelect: (ev: ClickMods) => void; onFocus: () => void; onDetails: () => void; monitor?: RowMonitor; searches?: MenuEntry[]
  /** The episode's Search runs: Search shows it on the selected row, a Searching lane on the others. */
  searching?: boolean
  /** What moss does to fetch the episode: a lane on the row, and the progress, the actions and the card when selected. */
  acq?: EpisodeActivity | null; admin?: boolean; actions: AcquisitionActions; onChoose?: () => void
}) {
  const label = ep.title || `episode ${ep.number}`
  const acqStatus = useEpisodeStatus({ a: acq, admin, actions, onChoose, searches, title: `${eyebrow} · ${ep.title || `Episode ${ep.number}`}` })
  // The "…" menu holds every action of the selected row: the status and its actions (the searches among them), or the
  // searches; then Details.
  const menu: MenuEntry[] = [...(acqStatus.active ? acqStatus.menu : searches), ...withSeparator([{ label: 'Details', icon: <InfoIcon />, onSelect: onDetails }])]
  const aired = airDate(ep.air_date)
  const status = notHereText(ep, monitor)
  const key = `${ep.season_number}-${ep.number}`
  return (
    <li id={`episode-${key}`} className={`td-ep is-missing${selected ? ' is-sel' : ''}${marked ? ' is-marked' : ''}${monitor?.unmonitored ? ' is-unmonitored' : ''}${acq ? ' has-acq' : ''}`} data-ep={key}>
      <span className="td-n">{ep.number}</span>
      {/* eslint-disable-next-line jsx-a11y/click-events-have-key-events, jsx-a11y/no-static-element-interactions -- the title button beside it is the keyboard way to select */}
      <div className="td-th" data-press="parent" data-material="tile" style={{ background: art(`${ep.season_number}-${ep.number}`, thumbSrc(ep.thumb_url)) }} onClick={onSelect} />
      <div className="td-txt">
        <button type="button" className="td-pick" aria-expanded={selected} onMouseDown={holdOnTitle} onClick={(event) => titleClick(event, onSelect, onDetails)} onFocus={onFocus} onKeyDown={(event) => { if (event.key === ' ' && selected) { event.preventDefault(); onDetails() } }}>
          {aired && <span className="td-eyebrow">{ep.availability === 'unaired' ? 'Airs' : 'Aired'} {aired}</span>}
          <b className="td-title">{ep.title || `Episode ${ep.number}`}</b>
          {ep.overview && <span className="td-d">{ep.overview}</span>}
        </button>
        <div className="td-more" inert={!selected}>
          <div className="td-more-in">
            {acqStatus.active
              ? <RowAcquisition a={acqStatus.active} admin={admin} controls={acqStatus.controls} onStatus={acqStatus.onStatus} />
              : <div className="td-acts">
                  {/* The searches as buttons, as on the details hero: an episode that is not here is fetched from its row. */}
                  {/* While its Search runs, Search shows it: the row then has no lane at the right. */}
                  {searches.flatMap((entry) => (typeof entry === 'object' && 'onSelect' in entry
                    ? [searching && entry.key === 'Search' ? <SearchingButton key="Search" /> : <button key={entry.label} type="button" className="td-ibtn td-details quiet" data-material="control" disabled={entry.disabled} aria-haspopup={entry.key === 'Search' ? undefined : 'dialog'} onClick={entry.onSelect}>{entry.icon}<span>{entry.label}</span></button>]
                    : []))}
                </div>}
          </div>
        </div>
      </div>
      {acq && !selected
        ? <span className="td-m acq-m"><StatusLane a={acq} /></span>
        : searching && !acq && !selected ? <span className="td-m acq-m"><SearchingLane /></span>
        : <span className="td-m">{acq ? minutes(ep.runtime_s) : status}</span>}
      <Menu label={`Actions for ${label}`} items={menu} triggerClassName="td-kebab quiet" triggerMaterial="control" triggerLabel={`Actions for ${label}`}><DotsIcon /></Menu>
      {acqStatus.dialogs}
    </li>
  )
}

/** Whether a plain click (no key that marks episodes) landed on the episode's title. */
const onTitle = (event: ClickMods & { target: EventTarget }) =>
  !event.shiftKey && !event.metaKey && !event.ctrlKey && event.target instanceof Element && !!event.target.closest('.td-title')

/** A press focuses the row, which opens it and closes the one above: the title would move away from under the pointer before
    the release. A press on the title waits for the click (titleClick). */
const holdOnTitle = (event: MouseEvent) => { if (onTitle(event)) event.preventDefault() }

/** A click on the title opens the episode's details, on any row. The row takes the focus, so it is the selected one when the
    details close. A click on the rest of the row selects it. */
function titleClick(event: MouseEvent<HTMLElement>, onSelect: (ev: ClickMods) => void, onDetails: () => void) {
  if (!onTitle(event)) return onSelect(event)
  event.currentTarget.focus({ preventScroll: true })
  onDetails()
}

/** Scrolls an episode row into view. In the title sheet only the sheet's body moves: the page under the sheet keeps its
    place (scrollIntoView would also scroll the window). */
export function revealRow(row: HTMLElement) {
  const box = row.closest<HTMLElement>('.drawer-body')
  if (!box) { row.scrollIntoView?.({ block: 'nearest', inline: 'nearest', behavior: scrollBehavior() }); return }
  const r = row.getBoundingClientRect()
  const b = box.getBoundingClientRect()
  const by = r.top < b.top ? r.top - b.top : r.bottom > b.bottom ? r.bottom - b.bottom : 0
  if (by) box.scrollBy?.({ top: by, behavior: scrollBehavior() })
}
