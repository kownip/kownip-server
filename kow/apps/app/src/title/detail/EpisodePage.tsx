// The page of one episode, over its series: the picture with the name, the facts and the buttons (beside each other on a wide screen), what
// it is about, the other episodes of the season, and who made it. Another episode of the row takes its place without a new page, so Back
// always leads to the series. Playing closes the page first, so the player is not under it.
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { CheckIcon, DownloadIcon, Drawer, RefreshIcon, SkeletonBar, TrashIcon, WarningIcon, WatchedIcon, scrollBehavior, type MenuEntry } from '@kow/shared'
import { SideScroll } from '../../SideScroll'
import { heroSrc, pageStillSrc, thumbSrc } from '../titleImages'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { useOpenItem } from '../../player/context'
import { episodeAddress } from '../askedEpisode'
import { EpisodeFacts } from '../EpisodeFacts'
import { useEpisodeStatus } from '../EpisodeStatus'
import { ReportProblemDialog } from '../ReportProblemDialog'
import { activityLabel, notFoundLine, problemOf, type AcquisitionActions, type EpisodeActivity } from '../acquisition'
import { isPartial, resumeAt, type Progress } from '../playback'
import { mainFile, useDownload } from '../titleMore'
import type { Peek } from '../transition'
import { setWatchedLabel } from '../watchedLabel'
import { LargeButton, arrivalButton, playButton, searchButton, type Large } from '../page/LargeButton'
import { Shelf } from '../page/Shelves'
import { TitleMenu } from '../page/TitleMenu'
import { Story } from '../page/TitleTop'
import { type Episode, type EpisodeListItem, type Link, type OwnedEpisode, type Play, type Season, type Series, episodeEyebrow, episodeKey, episodePlace, isOwned, left, notHereText, seasonLabel, share } from './model'
import { useEpisode, useEpisodeSubtitle, useWatchedToggle } from './hooks'
import { useTitlePhone } from '../titleFrame'
import { episodeMeta } from './EpisodeRow'
import { menuGroups } from './episodeSearches'
import { subtitleChoice } from './MovieMenus'
import '../page/TitleTop.css'
import './EpisodePage.css'

interface Picture { src?: string; missing?: boolean }

/** The picture of the episode. The next one fades in over the one before, once it has loaded. `missing`: the episode is not on the server, so
    its picture is grey. */
function Still({ src, missing }: Picture) {
  const [layers, setLayers] = useState<Picture[]>([{ src, missing }])
  const [loaded, setLoaded] = useState<string>()
  const last = layers.at(-1)!
  if (last.src !== src) setLayers([last, { src, missing }])
  else if (last.missing !== missing) setLayers([{ src, missing }]) // it arrived: the same picture, in its colours
  return (
    <div className="ep-pic" aria-hidden="true">
      {layers.map((layer, i) => layer.src
        ? <img key={layer.src} src={layer.src} alt="" decoding="async" data-missing={layer.missing || undefined} data-in={i < layers.length - 1 || loaded === layer.src || undefined} onLoad={() => setLoaded(layer.src)} />
        : <i key="none" data-in />)}
    </div>
  )
}

/** The picture, and the words and the buttons beside it or on its foot. The colours of the picture go on behind the page (`td-wash`). */
function Top({ src, missing, children }: Picture & { children: ReactNode }) {
  return (
    <>
      <div className="td-wash" aria-hidden="true"><div className="td-wash-img" data-missing={missing || undefined} style={src ? { background: `url("${src}") center / cover` } : undefined} /></div>
      <div className="ep-top">
        <Still src={src} missing={missing} />
        <div className="ep-copy">{children}</div>
      </div>
    </>
  )
}

/** An episode's page as it comes in from a card, with what the card shows: the still, the place, and Play when the card knows where it
    starts. The rest is a skeleton, and `EpisodePage` takes its place. */
export function EpisodePageOpening({ peek, onRest, onClose }: { peek: Peek; onRest: (resting: boolean) => void; onClose: () => void }) {
  const start = useRoomPlay()
  const { resume } = peek
  const play = () => { onClose(); start({ id: peek.episode!, title: peek.title, sub: peek.place, startMs: resume?.at || undefined }) }
  return (
    <Drawer variant="page" head="float" title={`${peek.title} ${peek.place ?? ''}`.trim()} address={episodeAddress(peek.id, peek.episode!)} onRest={onRest} onClose={onClose} className="ep">
      <Top src={peek.poster}>
        <div className="ep-words">
          <p className="ep-place">{peek.title} · {peek.place}</p>
          <h3 className="ep-title"><SkeletonBar width="62%" /></h3>
          <p className="ep-meta"><SkeletonBar width="38%" /></p>
        </div>
        <div className="big-row">
          {resume ? <LargeButton takesFocus large={playButton({ label: resume.at > 0 ? 'Resume' : 'Play', aside: resume.at > 0 ? resume.left : undefined, inPlayer: false, onPress: play })} /> : <SkeletonBar className="ep-play-sk" />}
        </div>
        <div className="ep-story" />
      </Top>
    </Drawer>
  )
}

/** What an episode that is here can do: its large button and its entries of the "…". */
function useOwned(ep: OwnedEpisode | undefined, progress: Progress | null | undefined, title: string, eyebrow: string, play: Play, onClose: () => void, rememberReturn: (id: string) => void): { large: Large | null; watching: MenuEntry[]; choices: MenuEntry[] } {
  const download = useDownload()
  const toggleWatched = useWatchedToggle()
  const { choices, subtitle, selectSubtitle } = useEpisodeSubtitle(ep, !!ep)
  const inPlayer = useOpenItem() === ep?.id && !!ep // open in the player already: Play would not start it again
  if (!ep) return { large: null, watching: [], choices: [] }
  const partial = isPartial(progress) && !inPlayer
  const watched = !!progress?.watched
  const start = (at: number | undefined) => { onClose(); play(ep.id, at, title, eyebrow, () => rememberReturn(ep.id)) }
  const save = download(mainFile(ep.files))
  return {
    large: playButton({ label: partial ? 'Resume' : 'Play', aside: partial ? left(progress!) : undefined, inPlayer, onPress: () => start(resumeAt(progress)) }),
    watching: [
      ...(partial ? [{ label: 'Play From Beginning', icon: <RefreshIcon />, onSelect: () => start(0) }] : []),
      { key: 'watched', label: setWatchedLabel(watched), icon: <WatchedIcon on={watched} />, onSelect: () => toggleWatched(ep.id, progress, (ep.runtime_s ?? 0) * 1000, ep.series_id) },
      ...(save ? [{ label: 'Download', icon: <DownloadIcon />, onSelect: save }] : []),
    ],
    choices: choices.length > 0 ? [subtitleChoice(choices, subtitle, selectSubtitle)] : [],
  }
}

export function EpisodePage({ ep, season, series, items, onEpisode, links, progress, play, onClose, rememberReturn, adminEntries, searching, onDelete, acq, activityOf, admin, actions, onChoose, enter, address }: {
  ep: EpisodeListItem; season: Season; series: Series
  /** The episodes of the season, and how another one takes the place of this one. */
  items: readonly EpisodeListItem[]; onEpisode: (ep: EpisodeListItem) => void
  links: (episode?: Episode) => Link[]; progress: ReadonlyMap<string, Progress>; play: Play; onClose: () => void; rememberReturn: (id: string) => void
  /** An administrator's searches (the first is the automatic one, which may run now), and Intro and credits for an episode held. */
  adminEntries: MenuEntry[]; searching: boolean
  /** An administrator's Delete of the episode's file, last in the "…". */
  onDelete?: () => void
  /** What moss does to fetch the episode or a better file of it. */
  acq: EpisodeActivity | null; activityOf: (e: EpisodeListItem) => EpisodeActivity | null; admin: boolean; actions: AcquisitionActions; onChoose?: () => void
  /** False: the page is in place at once (it takes the place of the one that came in, or the app was loaded on it). */
  enter?: boolean
  /** What the address bar shows while it is open. */
  address?: string
}) {
  const owned = isOwned(ep) ? ep : undefined
  const key = episodeKey(ep)
  const title = ep.title || `Episode ${ep.number}`
  const eyebrow = episodeEyebrow(series.title, season, ep)
  const full = useEpisode(ep.id).data
  const loading = useEpisode(ep.id).isPending && !!ep.id
  const body = useRef<HTMLDivElement>(null)
  const phone = useTitlePhone()
  const status = useEpisodeStatus({ a: acq, admin, actions, onChoose, searches: adminEntries, title: `${episodePlace(season, ep.number)} · ${title}`, phone })
  const here = useOwned(owned, owned && progress.get(owned.id), title, eyebrow, play, onClose, rememberReturn)
  const [reporting, setReporting] = useState(false)

  const first = adminEntries[0]
  const search = first && typeof first === 'object' && 'onSelect' in first ? first : undefined
  const large = here.large ?? (acq ? arrivalButton(acq, status.onStatus, true) : search ? searchButton(search.label, searching, search.onSelect) : null)
  const reason = !owned && acq ? problemOf(acq) ?? (acq.kind === 'not_found' ? notFoundLine(acq.request) : undefined) : undefined
  const entries = menuGroups(
    here.watching,
    here.choices,
    // Of an episode on its way the status has the searches.
    !owned && acq ? [] : !owned && search ? adminEntries.slice(1) : adminEntries,
    status.menu,
    owned ? [{ label: 'Report a Problem', icon: <WarningIcon />, onSelect: () => setReporting(true) }] : [],
    onDelete ? [{ label: 'Delete', icon: <TrashIcon />, tone: 'danger', onSelect: onDelete }] : [],
  )

  const change = (next: EpisodeListItem) => {
    onEpisode(next)
    body.current?.scrollTo?.({ top: 0, behavior: scrollBehavior() })
  }
  const still = ep.still_url ?? ep.thumb_url
  return (
    <Drawer variant="page" head="float" enter={enter} address={address} title={episodePlace(season, ep.number)} onClose={onClose} bodyRef={body} className="ep"
      actions={<TitleMenu bar label="More for This Episode" items={entries} />}>
      <Top src={still || owned ? pageStillSrc(still) : heroSrc(series.backdrop_url)} missing={!owned}>
        <div key={key} className="ep-words">
          <p className="ep-place">{series.title} · {episodePlace(season, ep.number)}</p>
          <h3 className="ep-title">{title}</h3>
          <p className="ep-meta">{episodeMeta(ep, !!owned)}</p>
        </div>
        <div className="big-row">
          {large && <LargeButton large={large} takesFocus />}
          <span className="big-end"><TitleMenu label="More for This Episode" items={entries} /></span>
        </div>
        {reason && <div className="tt-under"><p className="tt-error" data-tone={acq?.kind === 'not_found' ? 'quiet' : undefined}>{reason}</p></div>}
        {/* The same height for a long story, a short one and none, so that the row under it stays where it is. */}
        <div key={`story ${key}`} className="ep-story">{ep.overview && <Story text={ep.overview} />}</div>
      </Top>
      {items.length > 1 && <SeasonRow items={items} season={season} current={key} progress={progress} activityOf={activityOf} onEpisode={change} />}
      <div key={`facts ${key}`} className="ep-facts"><EpisodeFacts credits={full} pending={loading} file={owned ? mainFile(owned.files) : undefined} links={links(full)} /></div>
      {status.dialogs}
      {reporting && owned && <ReportProblemDialog kind="episode" id={owned.id} name={`${eyebrow} · ${title}`} onClose={() => setReporting(false)} />}
    </Drawer>
  )
}

/** The episodes of the season in one row, with the one on the page marked. */
function SeasonRow({ items, season, current, progress, activityOf, onEpisode }: {
  items: readonly EpisodeListItem[]; season: Season; current: string; progress: ReadonlyMap<string, Progress>
  activityOf: (e: EpisodeListItem) => EpisodeActivity | null; onEpisode: (ep: EpisodeListItem) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const name = seasonLabel(season.number)
  // It starts with the episode that the page opened on, once the row has its width (the page opens in an effect). A press on another one
  // moves it only as far as needed.
  const first = useRef(current)
  useEffect(() => {
    const row = box.current?.querySelector('ul')
    const on = row?.querySelector<HTMLElement>('[aria-current]')
    if (!row || !on) return
    if (current !== first.current) { on.scrollIntoView?.({ block: 'nearest', inline: 'nearest', behavior: scrollBehavior() }); return }
    if (typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(() => {
      if (!row.clientWidth) return
      watch.disconnect()
      row.scrollLeft += on.getBoundingClientRect().left - row.getBoundingClientRect().left - parseFloat(getComputedStyle(row).paddingLeft)
    })
    watch.observe(row)
    return () => watch.disconnect()
  }, [current])
  return (
    <div ref={box} className="ep-season">
      <Shelf name={name}>
        <SideScroll name={name} className="shelf-row">
          {items.map((e) => {
            const key = episodeKey(e)
            const held = isOwned(e)
            const p = held ? progress.get(e.id) : undefined
            const a = held ? null : activityOf(e)
            const src = thumbSrc(e.thumb_url)
            const on = key === current
            return (
              <li key={key}>
                <button type="button" className="ep-card" aria-current={on || undefined} data-missing={!held || undefined} onClick={on ? undefined : () => onEpisode(e)}>
                  <span className="ep-card-pic" data-material="tile">
                    {src && <img src={src} alt="" loading="lazy" decoding="async" />}
                    {p?.watched && <span className="ep-card-done" role="img" aria-label="Watched"><CheckIcon /></span>}
                    {isPartial(p) && <i className="td-prog"><i style={{ width: `${share(p!) * 100}%` } as CSSProperties} /></i>}
                  </span>
                  <small>{on ? 'This Episode' : `Episode ${e.number}`}</small>
                  <b>{e.title || `Episode ${e.number}`}</b>
                  {!held && <span>{a ? activityLabel(a) : notHereText(e, undefined)}</span>}
                </button>
              </li>
            )
          })}
        </SideScroll>
      </Shelf>
    </div>
  )
}
