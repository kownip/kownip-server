import { type Key, type RefObject, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useAcquisition, useErrorToast, useServerInfo, useToast } from '@kow/shared'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { episodeQuery, itemAudioKeys, itemAudioQuery, itemSubtitleKeys, seasonQuery, itemSubtitleQuery, progressKeys, progressQuery, seriesEpisodesQuery, seriesProgressKeys, seriesProgressQuery } from '../../queries/titles'
import { audioPickFor, saveItemAudio, saveSubtitle, setWatched, type Progress, type SavedAudio, type SavedPick, type SubtitlePick } from '../playback'
import { subtitleChoices, type AudioChoice, type SubtitleChoice } from '../specs'
import { mainFile } from '../titleMore'
import { markedWatched } from '../../changed'
import { type Movie, type OwnedEpisode, type Play, type Series, heldOnly, isHeldSeason, isOwned } from './model'

export function useProgress(id: string | undefined) {
  return useQuery(progressQuery(id))
}

/** The episode's files, for the playback line and the subtitle choices. Only fetched when `on`. */
export function useEpisode(id: string | undefined, on = true) {
  return useQuery({ ...episodeQuery(id), enabled: on })
}

/** One season's cast and crew, read when its details open. Null for a season that only the guide lists: moss has no
    details of it. */
export function useSeason(series: Series, number: number) {
  const stored = series.seasons.some((s) => s.number === number)
  const { data, isPending, isError } = useQuery({ ...seasonQuery(series.id, number), enabled: stored })
  return stored ? { data, isPending, isError } : { data: null, isPending: false, isError: false }
}

/** The seasons and episodes that a series page lists: all that the metadata provider knows or, without acquisition, only
    those the server holds. */
export function useSeriesGuide(seriesId: string) {
  const server = useServerInfo()
  const acquisition = useAcquisition()
  const guide = useQuery(seriesEpisodesQuery(seriesId))
  const data = useMemo(() => (server.isPending ? undefined : acquisition ? guide.data : guide.data && heldOnly(guide.data)), [server.isPending, acquisition, guide.data])
  return { data, isError: guide.isError, isFetching: guide.isFetching }
}

/** The seasons of a series that its page counts, as `useSeriesGuide` lists them. */
export function useListedSeasons(series: Series | undefined): Series['seasons'] {
  const acquisition = useAcquisition()
  const seasons = series?.seasons ?? []
  return acquisition ? seasons : seasons.filter(isHeldSeason)
}

/* ---- playback ---- */

/** Playing is the player's: it opens the player page, or swaps the stream when one is already in the corner. A movie's
    audio pick is saved on moss (per item, with its file), where the player reads it. Play sends the movie's choices on
    this page: the file picked in Video, and the audio and subtitle tracks that the page shows for the file. */
export function usePlayer(movie?: Movie) {
  const movieId = movie?.id
  const start = useRoomPlay()
  const toast = useToast()
  const client = useQueryClient()
  const [burn, setBurn] = useState<number>()
  const [subtitlePick, setSubtitlePick] = useState<SubtitlePick>()
  const [fileId, setFileId] = useState<string>()
  // The file that Video shows: the one picked, else the file playback is expected to start with.
  const shown = movie && (movie.files.find((f) => f.id === fileId) ?? mainFile(movie.files))
  // The choices list the tracks of the shown file, so a track pick names that file.
  const selectSubtitle = (n: number | undefined, choices: SubtitleChoice[]) => {
    setBurn(n)
    const choice = choices.find((c) => c.number === n)
    setSubtitlePick(n === undefined || !shown ? { off: true } : choice?.burn ? { burn: n, fileId: shown.id } : { track: n, fileId: shown.id })
  }
  const audio = useQuery({ ...itemAudioQuery(movieId ?? ''), enabled: !!movieId }).data
  const setAudio = (a: AudioChoice, file: { id: string }) => {
    if (!movieId) return
    const saved: SavedAudio = { ...(a.language ? { language: a.language } : {}), track: { number: a.number, fileId: file.id } }
    void client.cancelQueries({ queryKey: itemAudioKeys.one(movieId) })
    client.setQueryData(itemAudioKeys.one(movieId), saved)
    void saveItemAudio(movieId, { track: a.number, fileId: file.id, language: a.language }).catch(() => { toast("Couldn't save audio choice"); void client.invalidateQueries({ queryKey: itemAudioKeys.one(movieId) }) })
  }
  const choices = { ...(fileId ? { fileId } : {}), audio: audioPickFor(audio, shown), subtitle: subtitlePick }
  const play: Play = (itemId, from, label, sub, onNavigate) => start({ id: itemId, title: label, sub, startMs: from, onNavigate, ...(itemId === movieId ? choices : {}) })
  return { play, player: null, burn, setBurn: selectSubtitle, fileId, setFileId, audio, setAudio }
}

export function useWatchedToggle() {
  const client = useQueryClient()
  const showError = useErrorToast()
  return (itemId: string, progress: Progress | null | undefined, durationMs: number, seriesId?: string) => {
    // An episode with no runtime still needs a positive duration: moss refuses a save of 0.
    setWatched(itemId, !progress?.watched, durationMs > 0 ? durationMs : progress?.duration_ms || 1)
      .then(() => { markedWatched(client) })
      .then(() => Promise.all([client.invalidateQueries({ queryKey: progressKeys.item(itemId) }), ...(seriesId ? [client.invalidateQueries({ queryKey: seriesProgressKeys.series(seriesId) })] : [])]))
      .catch((err: unknown) => showError(err, "Couldn't save the watched state"))
  }
}

/** Marks every episode the server holds watched, or clears them all when each one already is watched. `none`: the server
    holds no episode. */
export function useSeriesWatchedToggle(seriesId: string) {
  const client = useQueryClient()
  const showError = useErrorToast()
  const guide = useSeriesGuide(seriesId).data
  const progress = useQuery(seriesProgressQuery(seriesId)).data
  const byId = new Map(progress?.items.map((entry) => [entry.episode_id, entry]) ?? [])
  const episodes = (guide?.items ?? []).filter(isOwned)
  const watched = episodes.length > 0 && episodes.every((e) => byId.get(e.id)?.watched)
  const toggle = () => {
    const changes = watched ? episodes : episodes.filter((e) => !byId.get(e.id)?.watched)
    Promise.all(changes.map((e) => setWatched(e.id, !watched, (e.runtime_s ?? 0) * 1000 || byId.get(e.id)?.duration_ms || 1)))
      .then(() => { markedWatched(client) })
      .catch((err: unknown) => showError(err, "Couldn't save the watched state"))
      .finally(() => Promise.all([client.invalidateQueries({ queryKey: seriesProgressKeys.series(seriesId) }), client.invalidateQueries({ queryKey: progressKeys.all })]))
  }
  return { watched, toggle, enabled: episodes.length > 0, none: !!guide && episodes.length === 0 }
}

/** Marks several episodes watched, or unwatched, in one go. */
export function useEpisodesWatched() {
  const client = useQueryClient()
  const showError = useErrorToast()
  return (episodes: readonly OwnedEpisode[], watched: boolean, progress: ReadonlyMap<string, Progress>) => {
    const seriesIds = new Set(episodes.map((e) => e.series_id))
    return Promise.all(episodes.map((e) => setWatched(e.id, watched, (e.runtime_s ?? 0) * 1000 || progress.get(e.id)?.duration_ms || 1)))
      .then(() => { markedWatched(client) })
      .catch((err: unknown) => showError(err, "Couldn't save the watched state"))
      .finally(() => Promise.all([...[...seriesIds].map((id) => client.invalidateQueries({ queryKey: seriesProgressKeys.series(id) })), client.invalidateQueries({ queryKey: progressKeys.all })]))
  }
}

/** Folds a selected episode row's action labels into icons, one at a time, until the actions fit on one row: Details
    first, then Subtitles, then Play. It sets `data-fold` on the row (0, all labelled, to 3) and fits again when the row
    resizes or a label changes (`labels`). */
export function useFoldedLabels(active: boolean, labels: string) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const row = ref.current
    if (!row || !active) return
    // The last action (Subtitles) sits at the row's right edge, so the actions always fill the row exactly. The browser
    // rounds scrollWidth and clientWidth in different ways, and at a fractional width (a scaled display, page zoom) a
    // full row can read 1px over: without the 1px allowance every label folds. A real overflow is wider than a pixel.
    const fit = () => {
      for (let fold = 0; fold <= 3; fold++) {
        row.dataset.fold = String(fold)
        if (row.scrollWidth <= row.clientWidth + 1) return
      }
    }
    fit()
    const watch = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(fit)
    watch?.observe(row)
    return () => watch?.disconnect()
  }, [active, labels])
  return ref
}

/** The element that scrolls the page around `el`: the nearest scrolling ancestor (the drawer body of a sheet), else the document. */
function pageScroller(el: Element): HTMLElement {
  for (let up = el.parentElement; up; up = up.parentElement) {
    const { overflowY } = getComputedStyle(up)
    if ((overflowY === 'auto' || overflowY === 'scroll') && up.scrollHeight > up.clientHeight) return up
  }
  return (document.scrollingElement as HTMLElement | null) ?? document.documentElement
}

/**
 * The episode list scrolls only while the page is at its end. Everywhere else the list is held (`data-held`: the browser
 * cannot scroll it by wheel, touch or key), so the scroll moves the page.
 *
 * Wheel: down moves the page to its end, then the list. Up moves the list back to its top, then the page, also when the
 * pointer is beside the list. What one wheel event does not use on the first goes to the second.
 *
 * A page that was at its end stays there when its size changes: a resized window, the other view, another season, text
 * that unfolds. Without this the page would stop part way with the list part way too.
 *
 * Off while `on` is false: a folded header, where the list fills the window, or a phone, where the page alone scrolls.
 * `key` is the list element's React key: a new key is a new element to hold.
 */
export function useListAfterPage(list: RefObject<HTMLElement | null>, on: boolean, key: Key) {
  /** The page is at its end, and was scrolled to get there. It outlives a change of the list's element. */
  const ended = useRef(false)
  const size = useRef('')
  useLayoutEffect(() => {
    const el = list.current
    const root = el?.closest<HTMLElement>('.td')
    if (!el || !root || !on) return
    const roomOf = (page: HTMLElement) => page.scrollHeight - page.clientHeight - page.scrollTop
    const check = () => {
      const page = pageScroller(el)
      // A scroll event can come from the change of size itself, so a new size is looked for first.
      const now = `${page.scrollHeight} ${page.clientHeight}`
      if (now !== size.current && ended.current && roomOf(page) > 1) page.scrollBy({ top: roomOf(page), behavior: 'instant' })
      size.current = now
      const atEnd = roomOf(page) <= 1
      ended.current = atEnd && page.scrollTop > 0
      el.toggleAttribute('data-held', !atEnd)
    }
    const wheel = (event: WheelEvent) => {
      // The browser has this gesture already when it cannot be cancelled: to scroll here too would move things twice.
      if (!event.cancelable || event.defaultPrevented || event.ctrlKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return
      const page = pageScroller(el)
      // A menu or a dialog over the page scrolls on its own.
      if (!(event.target instanceof HTMLElement || event.target instanceof SVGElement)) return
      if (!el.contains(event.target) && pageScroller(event.target) !== page) return
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? page.clientHeight : 1
      const delta = event.deltaY * unit
      const room = roomOf(page)
      if (delta > 0 && room > 1) {
        event.preventDefault()
        const used = Math.min(delta, room)
        page.scrollBy({ top: used, behavior: 'instant' })
        if (delta > used) el.scrollBy({ top: delta - used, behavior: 'instant' })
      } else if (delta < 0 && el.scrollTop > 0) {
        event.preventDefault()
        const used = Math.min(-delta, el.scrollTop)
        el.scrollBy({ top: -used, behavior: 'instant' })
        if (-delta > used) page.scrollBy({ top: delta + used, behavior: 'instant' })
      }
    }
    check()
    root.addEventListener('wheel', wheel, { passive: false })
    // Captured on the document: the page is the window, or the body of a title sheet.
    document.addEventListener('scroll', check, { capture: true, passive: true })
    window.addEventListener('resize', check)
    const watch = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(check)
    watch?.observe(el)
    watch?.observe(root)
    return () => {
      root.removeEventListener('wheel', wheel)
      document.removeEventListener('scroll', check, { capture: true })
      window.removeEventListener('resize', check)
      watch?.disconnect()
      el.removeAttribute('data-held')
    }
  }, [list, on, key])
  // A folded header or a phone has no end to keep.
  useLayoutEffect(() => { if (!on) ended.current = false }, [on])
}

/** Ends the list in the middle of a row, so that it shows there is more below: `--td-cut` (TitleDetail.css) takes off what is over.
    The rows are looked at where the list stands now. A list with nothing more below is not cut. */
export function cutMidRow(el: HTMLElement) {
  el.style.removeProperty('--td-cut')
  if (el.scrollTop + el.clientHeight >= el.scrollHeight - 1) return
  const box = el.getBoundingClientRect()
  // The list may be zoomed: the cut is a length inside the zoom.
  const zoom = box.height / el.offsetHeight || 1
  let end: number | undefined
  for (const row of el.querySelectorAll('[data-ep]')) {
    const { top, height } = row.getBoundingClientRect()
    const middle = top + height / 2
    if (middle > box.bottom) break
    if (middle > box.top + box.height / 2) end = middle
  }
  if (end !== undefined) el.style.setProperty('--td-cut', `${((box.bottom - end) / zoom).toFixed(1)}px`)
}

/** The dialog behind "File info": what is on disk, for the person who asks. */
/* ---- the episode list ---- */

/** An episode's saved subtitle choice and the way to change it (saved on moss per item). Asked only while `on`. */
export function useEpisodeSubtitle(ep: OwnedEpisode, on: boolean) {
  const toast = useToast()
  const client = useQueryClient()
  const file = mainFile(ep.files)
  const saved = useQuery({ ...itemSubtitleQuery(ep.id), enabled: on })
  const savedPick = saved.data && ('off' in saved.data.pick || saved.data.fileId === file?.id) ? saved.data.pick : undefined
  const subtitle = savedPick && ('track' in savedPick ? savedPick.track : 'burn' in savedPick ? savedPick.burn : undefined)
  const selectSubtitle = (n: number | undefined) => {
    const choice = subtitleChoices(file).find((c) => c.number === n)
    const pick: SavedPick = n === undefined ? { off: true } : choice?.burn ? { burn: n } : { track: n }
    void client.cancelQueries({ queryKey: itemSubtitleKeys.one(ep.id) })
    client.setQueryData(itemSubtitleKeys.one(ep.id), { pick, fileId: file?.id })
    void saveSubtitle(ep.id, pick, file?.id).catch(() => { toast("Couldn't save subtitle choice"); void client.invalidateQueries({ queryKey: itemSubtitleKeys.one(ep.id) }) })
  }
  return { choices: subtitleChoices(file), subtitle, selectSubtitle }
}
