// A title's More menu (⋯): the admin title actions at the top, the general items below, and the dialogs they open.
// The title page and the library's poster cards show the same menu, so both build it here.
import { useEffect, useState, type ReactNode } from 'react'
import {
  CalendarIcon, DownloadIcon, InfoIcon, MinusIcon, UserIcon, WarningIcon,
  useErrorToast, type components, type MenuEntry,
  useLayerEntry,
} from '@kow/shared'
import { useQuery } from '@tanstack/react-query'
import { continueEntryOf } from '../queries/continueWatching'
import type { LoadedTitle } from '../queries/titleCalls'
import { continueQuery } from '../queries/titles'
import { downloadFile } from './playback'
import { fileRows } from './EpisodeFacts'
import { useTitleActionEntries, type TitleAction } from './TitleActions'
import { RequestCard } from '../search/RequestCard'
import { useSeriesCalendar } from '../calendar/useCalendarToggle'
import { useRemoveFromContinue } from './useRemoveFromContinue'
import { MovieMonitoringDialog, SeriesMonitoringDialog } from './MonitoringDialog'
import { ManageFilesDialog } from './ManageFilesDialog'
import { HistoryDialog } from './HistoryDialog'
import { SegmentsDialog } from './SegmentsDialog'
import { EditTitleDialog } from './EditTitleDialog'
import { DeleteTitleDialog } from './DeleteTitleDialog'
import { movieTarget, useTitleSearch, useWantedCount } from './searches'
import { searchMovieReleases } from '../queries/releases'
import { ReleaseSearch } from './ReleaseSearch'
import { ReportProblemDialog } from './ReportProblemDialog'

type VideoFile = components['schemas']['VideoFile']

/** The file playback picks: the first playable one, else the first. */
export const mainFile = (files: VideoFile[] | undefined) => files?.find((f) => f.playable) ?? files?.[0]

/** Download for an item: saves `file` (the one playback picks). Undefined when there is no file, so the action is hidden. */
export function useDownload() {
  const showError = useErrorToast()
  return (file: VideoFile | undefined) => file && (() => {
    downloadFile(file.id).catch((err: unknown) => showError(err, "Couldn't start the download"))
  })
}

export function FileInfoDialog({ file, pending, label, what, onClose }: { file?: VideoFile; pending: boolean; label: string; what: string; onClose: () => void }) {
  const [dialog, setDialog] = useState<HTMLDialogElement | null>(null)
  useEffect(() => { if (dialog && !dialog.open) dialog.showModal() }, [dialog])
  useLayerEntry(dialog, onClose)
  const rows = file ? fileRows(file) : []
  return (
    <dialog ref={setDialog} className="td-info" data-material="sheet" onClose={onClose}>
      <h3>File info</h3>
      <p className="td-info-sub">{label}</p>
      {pending ? <p>Loading…</p> : !file ? <p>No file is attached to this {what}.</p> : (
        <dl className="td-kv">{rows.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>
      )}
      <form method="dialog"><button type="submit" className="btn sm">Close</button></form>
    </dialog>
  )
}

/** The More menu of one title and the dialogs it opens (render `dialogs` beside the menu).
    `title` is the loaded title. A poster card knows only the id, kind and name until it loads, so it may be undefined:
    the entries are all there, File info shows Loading…, and Manual Search and the Monitoring dialog wait for it, and Download (which
    needs the file) appears once it has loaded. `fileId` is the movie version to download (the Version menu's pick);
    without it, the one Play starts with. */
export function useTitleMore({ kind, id, name, title, fileId, canOpenInfo = true, onDeleted }: {
  kind: 'movie' | 'series'
  id: string
  name: string
  title?: LoadedTitle
  fileId?: string
  /** Whether Get Info has an Open button for a title in a library. The title's own page turns it off. */
  canOpenInfo?: boolean
  onDeleted: () => void
}): { more: MenuEntry[]; dialogs: ReactNode; /** Opens the title's information modal (Get Info). */ openInfo: () => void } {
  const download = useDownload()
  const movie = title?.kind === 'movie' ? title.movie : undefined
  const movieFile = movie ? movie.files.find((f) => f.id === fileId) ?? mainFile(movie.files) : undefined
  const downloadMovie = movie ? download(movieFile) : undefined
  const [showInfo, setShowInfo] = useState(false)
  const [titleInfo, setTitleInfo] = useState(false)
  const startSearch = useTitleSearch()
  const onSearchMonitored = () => void startSearch(kind, id)
  const wanted = useWantedCount(kind === 'series' ? id : undefined)
  const [manualMovie, setManualMovie] = useState(false)
  // The title editing dialog that is open (Manage files, History, Intro and credits, Monitoring, Edit, Delete).
  const [dialog, setDialog] = useState<TitleAction | null>(null)
  const closeDialog = () => setDialog(null)
  const openAction: Partial<Record<TitleAction, () => void>> = {
    files: () => setDialog('files'), history: () => setDialog('history'), segments: () => setDialog('segments'), monitoring: () => setDialog('monitoring'), edit: () => setDialog('edit'), delete: () => setDialog('delete'),
  }
  const ref = { kind, id, title: name }
  const [reporting, setReporting] = useState(false)
  const reportEntry: MenuEntry = { label: 'Report a problem', icon: <WarningIcon />, onSelect: () => setReporting(true) }
  const calendar = useSeriesCalendar(title?.kind === 'series' ? title.series : undefined)
  const onContinue = useQuery({ ...continueQuery(), enabled: !!title, select: (list) => continueEntryOf(list, { kind, id }) }).data
  const removeFromContinue = useRemoveFromContinue()
  const continueEntries: MenuEntry[] = onContinue ? [{ label: 'Remove from Continue watching', icon: <MinusIcon />, onSelect: () => removeFromContinue({ itemId: onContinue.item_id, title: name }) }] : []
  const baseMore: MenuEntry[] = kind === 'movie'
    ? [...continueEntries, { label: 'File info', icon: <InfoIcon />, onSelect: () => setShowInfo(true) }, ...(downloadMovie ? [{ label: 'Download', icon: <DownloadIcon />, onSelect: downloadMovie }] : []), reportEntry]
    : [...continueEntries, ...(calendar ? [{ label: calendar.on ? 'Remove from calendar' : 'Add to calendar', icon: <CalendarIcon />, onSelect: calendar.toggle }] : []), reportEntry]
  const manualMovieEntry: MenuEntry = { label: 'Manual Search', icon: <UserIcon />, onSelect: () => setManualMovie(true) }
  // An administrator finds the title actions at the top, with the general items below them. Search Movie there is the
  // film's one automatic search, with Manual Search after it.
  const adminMenu = useTitleActionEntries({ kind, onSearchMonitored, wanted, open: openAction, searchExtras: kind === 'movie' ? [manualMovieEntry] : [] })
  const rest = adminMenu.entries.length ? [...adminMenu.entries.slice(1), ...(baseMore.length ? ['separator' as const, ...baseMore] : [])] : baseMore
  // Get Info is first, for everyone: the same modal as a search result's.
  const infoEntry: MenuEntry = { label: 'Get Info', icon: <InfoIcon />, onSelect: () => setTitleInfo(true) }
  const more: MenuEntry[] = [infoEntry, ...(rest.length ? ['separator' as const, ...rest] : [])]
  const movieName = movie ? (movie.year ? `${movie.title} (${movie.year})` : movie.title) : name

  const poster = title ? (title.kind === 'movie' ? title.movie : title.series).poster_url : undefined
  const dialogs = <>
    {titleInfo && <RequestCard hit={{ id, kind, title: name, poster_url: poster }} libraryItem canOpen={canOpenInfo} onClose={() => setTitleInfo(false)} />}
    {showInfo && <FileInfoDialog file={movieFile} pending={!title} label={movieName} what="movie" onClose={() => setShowInfo(false)} />}
    {manualMovie && movie && <ReleaseSearch what={movieName} queryKey={['movie', id]}
      load={(refresh) => searchMovieReleases(id, refresh)} target={movieTarget(movie)} onClose={() => setManualMovie(false)} />}
    {adminMenu.dialogs}
    {dialog === 'monitoring' && title && (title.kind === 'series'
      ? <SeriesMonitoringDialog series={title.series} onClose={closeDialog} />
      : <MovieMonitoringDialog movie={title.movie} onClose={closeDialog} />)}
    {reporting && <ReportProblemDialog kind={kind} id={id} name={movieName} onClose={() => setReporting(false)} />}
    {dialog === 'files' && <ManageFilesDialog title={ref} onClose={closeDialog} onDeleteTitle={openAction.delete!} />}
    {dialog === 'history' && <HistoryDialog title={ref} onClose={closeDialog} />}
    {dialog === 'segments' && <SegmentsDialog series={{ id, title: name, library_id: title?.kind === 'series' ? title.series.library_id : undefined }} onClose={closeDialog} />}
    {dialog === 'edit' && <EditTitleDialog title={ref} onClose={closeDialog} />}
    {dialog === 'delete' && <DeleteTitleDialog title={ref} onClose={closeDialog} onDeleted={() => { closeDialog(); onDeleted() }} />}
  </>
  return { more, dialogs, openInfo: () => setTitleInfo(true) }
}
