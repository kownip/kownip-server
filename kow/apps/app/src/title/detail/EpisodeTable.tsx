import { useEffect, useRef, useState } from 'react'
import { BookmarkIcon, BookmarkOffIcon, Checkbox, DotsIcon, Menu, SearchIcon, useStateChange, type MenuEntry } from '@kow/shared'
import { ReportProblemDialog } from '../ReportProblemDialog'
import { isPartial, resumeAt, type Progress } from '../playback'
import { audioFormat, resolution, subtitleChoices, videoCodecName } from '../specs'
import { mainFile, useDownload } from '../titleMore'
import type { EpisodeActivity } from '../acquisition'
import { EpisodeStateMark, episodeState } from './EpisodeState'
import { segmentSummary, type EpisodeSegments } from './segmentSummary'
import { type EpisodeListItem, type MonitorOff, type Play, type RowMonitor, airDate, episodeKey, isOwned, minutes } from './model'
import { useWatchedToggle } from './hooks'
import { episodeMenu } from './EpisodeRow'

/** How a click on a row marks it: a plain click flips the row, and shift marks the range. */
export type TableMark = (key: string, how: 'range' | 'toggle') => void

/** Where the header row stays while the rows scroll: under the page's top bar (px, `--td-stick`). */
const STICK = 88

/** The Monitored column's words, for the bookmark's name and its tip. */
const OFF_TIP: Record<MonitorOff, string> = {
  series: 'Not monitored: the series is off',
  season: 'Not monitored: the season is off',
  episode: 'Not Monitored',
}

/** Up to three subtitle languages as codes, then "+N" for the rest. */
const SUBS_SHOWN = 3

/** The compact episode list, for an administrator's work on many episodes at once. One line per episode (two on a
    phone). A click anywhere on a line marks it, shift marks a range, and a double click opens the details (its two clicks
    mark and unmark the line first, so the marks end as they were). A tap does the same: the row has no hover look on a touch
    screen, so the first tap is a click, not a hover. The number turns into a check box on hover, and every number shows its box while any episode is marked (not on a phone: the row's fill is enough there). The Status column says
    where the episode is (EpisodeState.tsx): its quality when it is here, a download or search that runs, not aired,
    missing (search wants it), or a dash (search does not). The Monitored column has a filled bookmark for an episode that
    search wants and a crossed one for an episode it leaves out; a click turns it over. The column after it has a Search
    button for a monitored episode, which grows in when the bookmark fills and starts the episode's automatic search. It shows only while the series is
    monitored, and then the rows that search leaves out are greyed out. A click on the Intro/Credits cell opens that
    dialog for the episode. `segments` holds each episode file's segments and hand-set kinds, by episode id;
    undefined hides the column (while they load, or for a season moss does not scan). */
export function EpisodeTable({ items, marks, onMark, onMarkAll, progress, eyebrow, play, monitorOf, adminEntries, searching, activityOf, quality, segments, onSegments, onMonitor, onSearch, onDelete, onDetails }: {
  items: readonly EpisodeListItem[]; marks: ReadonlySet<string>; onMark: TableMark; onMarkAll: (on: boolean) => void
  progress: ReadonlyMap<string, Progress>; eyebrow: (e: EpisodeListItem) => string; play: Play
  monitorOf: (e: EpisodeListItem) => RowMonitor | undefined; adminEntries: (e: EpisodeListItem) => MenuEntry[]
  searching: (e: EpisodeListItem) => boolean; activityOf: (e: EpisodeListItem) => EpisodeActivity | null
  /** The quality name of each file, by file id (moss's admin file list); the resolution stands in until it loads. */
  quality?: ReadonlyMap<string, string>
  segments?: ReadonlyMap<string, EpisodeSegments>
  /** Opens the Intro/Credits dialog of an episode. */
  onSegments: (e: EpisodeListItem) => void
  /** Turns an episode's monitored flag on or off. Without it (the series is not monitored) there is no Monitored column. */
  onMonitor?: (e: EpisodeListItem, monitored: boolean) => void
  /** Starts an episode's automatic search, or undefined when it cannot. */
  onSearch?: (e: EpisodeListItem) => (() => void) | undefined
  /** An administrator's Delete of an episode's file, or undefined when it has none. */
  onDelete?: (e: EpisodeListItem) => (() => void) | undefined
  onDetails: (key: string) => void
}) {
  const monitoring = !!onMonitor && items.some((e) => monitorOf(e))
  const all = items.length > 0 && items.every((e) => marks.has(episodeKey(e)))
  const some = !all && items.some((e) => marks.has(episodeKey(e)))
  // The glass behind the header shows once rows pass under it.
  const start = useRef<HTMLElement>(null)
  const [under, setUnder] = useState(false)
  useEffect(() => {
    const mark = start.current
    if (!mark || typeof IntersectionObserver === 'undefined') return
    const watch = new IntersectionObserver(([entry]) => setUnder(!entry!.isIntersecting && entry!.boundingClientRect.top < (entry!.rootBounds?.top ?? 0)), { rootMargin: `-${STICK}px 0px 0px` })
    watch.observe(mark)
    return () => watch.disconnect()
  }, [])
  return (
    <>
      <i ref={start} className="td-table-start" aria-hidden="true" />
      <div className="td-table-glass" data-material="bar" data-on={under || undefined} aria-hidden="true" />
      <table className="td-table" data-marking={all || some || undefined}>
        <thead>
          <tr>
            <th className="td-tc-lead"><Checkbox aria-label="Select All Episodes" checked={all} indeterminate={some} onChange={() => onMarkAll(!all)} /></th>
            <th className="td-tc-title" scope="col">Title</th>
            <th className="td-tc-date" scope="col">Aired</th>
            <th className="td-tc-run" scope="col">Length</th>
            <th className="td-tc-status" scope="col">Status</th>
            <th className="td-tc-video" scope="col">Video</th>
            <th className="td-tc-audio" scope="col">Audio</th>
            <th className="td-tc-subs" scope="col">Subtitles</th>
            {segments && <th className="td-tc-seg" scope="col">Intro/Credits</th>}
            {monitoring && <th className="td-tc-mon" scope="col">Monitored</th>}
            {monitoring && onSearch && <th className="td-tc-search"><span className="td-sr">Search</span></th>}
            <th className="td-tc-act"><span className="td-sr">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {items.map((e) => (
            <TableRow key={episodeKey(e)} ep={e} marked={marks.has(episodeKey(e))} onMark={onMark} progress={isOwned(e) ? progress.get(e.id) : undefined} eyebrow={eyebrow(e)} play={play}
              monitor={monitorOf(e)} adminEntries={adminEntries(e)} searching={searching(e)} acq={activityOf(e)} quality={quality}
              segments={segments && isOwned(e) ? segments.get(e.id) : undefined} showSegments={!!segments} showMonitor={monitoring} showSearch={monitoring && !!onSearch}
              onSegments={() => onSegments(e)} onMonitor={(on) => onMonitor?.(e, on)} onSearch={onSearch?.(e)} onDelete={onDelete?.(e)} onDetails={() => onDetails(episodeKey(e))} />
          ))}
        </tbody>
      </table>
    </>
  )
}

/** The flag of an episode: a click turns it over, and the row is not marked. */
function MonitorToggle({ label, off, onMonitor }: { label: string; off?: MonitorOff; onMonitor: (monitored: boolean) => void }) {
  const button = useStateChange<HTMLButtonElement>(!off)
  return (
    <button ref={button} type="button" className="td-mon" data-on={off ? undefined : true} aria-pressed={!off} aria-label={`Monitor ${label}`}
      title={off ? `${OFF_TIP[off]}. Click to monitor.` : 'Monitored. Click to stop.'}
      onClick={(event) => { event.stopPropagation(); onMonitor(!!off) }} onDoubleClick={(event) => event.stopPropagation()}>
      {off ? <BookmarkOffIcon /> : <BookmarkIcon filled />}
    </button>
  )
}

function TableRow({ ep, marked, onMark, progress, eyebrow, play, monitor, adminEntries, searching, acq, quality, segments, showSegments, showMonitor, showSearch, onSegments, onMonitor, onSearch, onDelete, onDetails }: {
  ep: EpisodeListItem; marked: boolean; onMark: TableMark; progress?: Progress | null; eyebrow: string; play: Play; monitor?: RowMonitor
  adminEntries: MenuEntry[]; searching: boolean; acq: EpisodeActivity | null; quality?: ReadonlyMap<string, string>
  /** The episode file's segments; undefined for one with no probed file. */
  segments?: EpisodeSegments; showSegments: boolean; showMonitor: boolean; showSearch: boolean; onSegments: () => void; onMonitor: (monitored: boolean) => void; onSearch?: () => void; onDelete?: () => void; onDetails: () => void
}) {
  const download = useDownload()
  const toggleWatched = useWatchedToggle()
  const [reporting, setReporting] = useState(false)
  const key = episodeKey(ep)
  const owned = isOwned(ep)
  const label = ep.title || `Episode ${ep.number}`
  const file = owned ? mainFile(ep.files) : undefined
  const video = file?.tracks.find((t) => t.type === 'video')
  const audios = file?.tracks.filter((t) => t.type === 'audio') ?? []
  const audio = audios.find((t) => t.default) ?? audios[0]
  const subs = [...new Set(subtitleChoices(file).map((c) => c.code))]
  const res = resolution(video)
  const hdr = video?.hdr_format === 'dolby_vision' ? 'DV' : video?.hdr_format === 'hdr10' ? 'HDR10' : video?.hdr_format === 'hlg' ? 'HLG' : undefined
  const state = episodeState(ep, acq, searching, monitor, (file && quality?.get(file.id)) || res)
  const off = monitor?.unmonitored ? monitor.off ?? 'episode' : undefined
  // Greyed out only beside the Monitored column, which says why.
  const dim = showMonitor && !!off
  const none = <span className="td-tnone">—</span>
  const entries: MenuEntry[] = owned
    ? episodeMenu({ watched: !!progress?.watched, play: { resume: isPartial(progress), onSelect: () => play(ep.id, resumeAt(progress), label, eyebrow) }, playFromStart: () => play(ep.id, 0, label, eyebrow), toggleWatched: () => toggleWatched(ep.id, progress, (ep.runtime_s ?? 0) * 1000, ep.series_id), onDetails, download: download(file), onReport: () => setReporting(true), adminEntries, onDelete })
    : [...adminEntries, ...(adminEntries.length ? ['separator' as const] : []), { label: 'Details', onSelect: onDetails }]
  const subBadges = subs.length > 0 && <>{subs.slice(0, SUBS_SHOWN).map((code) => <span key={code} className="td-badge">{code}</span>)}{subs.length > SUBS_SHOWN && <span className="td-badge td-badge-more">+{subs.length - SUBS_SHOWN}</span>}</>
  return (
    <tr className={`td-tr${marked ? ' is-marked' : ''}${!owned ? ' is-missing' : ''}${dim ? ' is-unmonitored' : ''}`} data-ep={key} data-press aria-selected={marked}
      onMouseDown={(event) => { if (event.shiftKey || event.detail > 1) event.preventDefault() }}
      onClick={(event) => onMark(key, event.shiftKey ? 'range' : 'toggle')} onDoubleClick={onDetails}>
      <td className="td-tc-lead">
        <span className="td-tlead">
          <span className="td-tnum" aria-hidden="true">{ep.number}</span>
          <Checkbox aria-label={`Select ${label}`} checked={marked} onChange={() => {}} />
        </span>
      </td>
      <td className="td-tc-title">
        {/* A plain click opens the details; with shift, cmd or ctrl it marks the row, as on the rest of it. */}
        <button type="button" className="td-ttl" aria-haspopup="dialog"
          onClick={(event) => { if (event.shiftKey || event.metaKey || event.ctrlKey) return; event.stopPropagation(); onDetails() }}
          onDoubleClick={(event) => event.stopPropagation()}>{label}</button>
      </td>
      <td className="td-tc-date"><span>{airDate(ep.air_date) || none}</span></td>
      <td className="td-tc-run"><span>{minutes(ep.runtime_s) || none}</span></td>
      <td className="td-tc-status" data-state={state.kind}><EpisodeStateMark state={state} /></td>
      <td className="td-tc-video">{video?.codec ? <><span className="td-badge td-badge-fact">{videoCodecName(video.codec)}</span>{hdr && <span className="td-badge td-badge-hdr" title={hdr === 'DV' ? 'Dolby Vision' : undefined}>{hdr}</span>}</> : none}</td>
      <td className="td-tc-audio">{audio ? <><span className="td-badge td-badge-fact">{audioFormat(audio)}</span>{audios.length > 1 && <span className="td-tmore"> +{audios.length - 1}</span>}</> : none}</td>
      <td className="td-tc-subs">{subBadges || (owned ? <span className="td-tnone">None</span> : none)}</td>
      {showSegments && (
        <td className="td-tc-seg">
          {segments ? <SegmentMeter file={segments} name={label} onOpen={onSegments} /> : none}
        </td>
      )}
      {showMonitor && (
        <td className="td-tc-mon">
          {monitor && (
            <MonitorToggle label={label} off={off} onMonitor={onMonitor} />
          )}
        </td>
      )}
      {showSearch && (
        <td className="td-tc-search">
          {/* Only while the episode is monitored: it grows in when the bookmark fills. */}
          {monitor && onSearch && (
            <button type="button" className="td-msearch" data-shown={!off || undefined} inert={!!off} aria-label={`Search for ${label}`}
              title={searching ? 'Searching…' : 'Search'} disabled={searching}
              onClick={(event) => { event.stopPropagation(); onSearch() }} onDoubleClick={(event) => event.stopPropagation()}>
              <SearchIcon />
            </button>
          )}
        </td>
      )}
      {/* A phone shows the facts of the columns above as one line under the title. */}
      <td className="td-tc-meta" aria-hidden="true">
        <span className="td-tmeta-txt">{[airDate(ep.air_date), res, video?.codec && videoCodecName(video.codec)].filter(Boolean).join(' · ')}</span>
        {subs.length > 0 && <span className="td-tmeta-subs"><span className="td-badge">{subs[0]}</span>{subs.length > 1 && <span className="td-badge td-badge-more">+{subs.length - 1}</span>}</span>}
      </td>
      <td className="td-tc-act" data-press="none" onClick={(event) => event.stopPropagation()}>
        <Menu label={`Actions for ${label}`} items={entries} triggerClassName="td-tmenu quiet" triggerLabel={`Actions for ${label}`}><DotsIcon /></Menu>
        {reporting && owned && <ReportProblemDialog kind="episode" id={ep.id} name={`${eyebrow} · ${label}`} onClose={() => setReporting(false)} />}
      </td>
    </tr>
  )
}

/** Intro and credits as a two-part bar and one word (Both, Intro, Outro, None). A part is green when found, a muted
    fill when set by hand to none (the episode has none), and an empty track when not found. The word is bright when
    both parts are done. The whole cell is a button that opens the Intro/Credits dialog; it does not mark the row. */
function SegmentMeter({ file, name, onOpen }: { file: EpisodeSegments; name: string; onOpen: () => void }) {
  const s = segmentSummary(file)
  const text = s.parts.map((p) => p.text).join('. ')
  return (
    <button type="button" className="td-segm" data-complete={s.complete || undefined} title={text} aria-label={`Intro/Credits for ${name}: ${text}`}
      onClick={(event) => { event.stopPropagation(); onOpen() }} onDoubleClick={(event) => event.stopPropagation()}>
      <span className="td-segm-bar" aria-hidden="true">{s.parts.map((p) => <i key={p.kind} data-state={p.state} />)}</span>
      <span className="td-segm-label" aria-hidden="true">{s.label}</span>
    </button>
  )
}
