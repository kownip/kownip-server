import { useLayoutEffect, useMemo, useRef, useState } from 'react'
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

/** An episode's saved subtitle choice and the way to change it (saved on moss per item). Asked only while `on`. */
export function useEpisodeSubtitle(ep: OwnedEpisode | undefined, on: boolean) {
  const id = ep?.id ?? ''
  const toast = useToast()
  const client = useQueryClient()
  const file = ep && mainFile(ep.files)
  const saved = useQuery({ ...itemSubtitleQuery(id), enabled: on })
  const savedPick = saved.data && ('off' in saved.data.pick || saved.data.fileId === file?.id) ? saved.data.pick : undefined
  const subtitle = savedPick && ('track' in savedPick ? savedPick.track : 'burn' in savedPick ? savedPick.burn : undefined)
  const selectSubtitle = (n: number | undefined) => {
    const choice = subtitleChoices(file).find((c) => c.number === n)
    const pick: SavedPick = n === undefined ? { off: true } : choice?.burn ? { burn: n } : { track: n }
    void client.cancelQueries({ queryKey: itemSubtitleKeys.one(id) })
    client.setQueryData(itemSubtitleKeys.one(id), { pick, fileId: file?.id })
    void saveSubtitle(id, pick, file?.id).catch(() => { toast("Couldn't save subtitle choice"); void client.invalidateQueries({ queryKey: itemSubtitleKeys.one(id) }) })
  }
  return { choices: subtitleChoices(file), subtitle, selectSubtitle }
}
