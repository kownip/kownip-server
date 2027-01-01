// The title page's searches, for an administrator: Search Monitored (a series) and Search Movie start a moss job and
// follow it in a toast; an episode's Search waits for its answer; Manual Search lists releases to grab
// (ReleaseSearch.tsx). See docs/title-management.md, section 6.
import { useCallback, useEffect, useRef, useState } from 'react'
import { useQueries, useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, POLL, jobQuery, pollActiveJob, useAcquisition, useAuth, useErrorToast, useToast, type JobStarted, type components } from '@kow/shared'
import { createGrab, searchEpisode, searchTitle, type EpisodeSearchResult, type FoundRelease, type GrabInput, type GrabTarget } from '../queries/releases'
import { seriesEpisodesQuery } from '../queries/titles'
import { isWanted } from './Monitoring'
import { monitoringQuery } from '../queries/titleAdmin'
import { refreshAcquisition } from './acquisition'
import { expectDownloads, followSearch, jobsChanged } from '../changed'

type Job = components['schemas']['Job']
export type TitleSearchJobResult = components['schemas']['TitleSearchJobResult']
type Series = components['schemas']['Series']
type Movie = components['schemas']['Movie']


/** How often a running search job is read. Tests make it short. */
export const searchTiming: { pollMs: number } = { pollMs: POLL.live }

/** The message for 409 `no_profile`: moss needs a quality profile to judge releases. */
export const NO_PROFILE = 'Add a quality profile first.'
export const isNoProfile = (err: unknown) => err instanceof ApiError && err.code === 'no_profile'

const ENDED = new Set<Job['state']>(['completed', 'failed', 'canceled'])

/** True when a job's result is a title search's (the only one with `searches`). */
const isTitleSearchResult = (r: Job['result']): r is TitleSearchJobResult => !!r && 'searches' in r

/** A search that found a release which waits before it is downloaded (the delay of the Downloads settings). */
function heldOutcome(found: string, held?: { release_title?: string; held_until?: string }): string {
  const until = held?.held_until ? ` until ${new Date(held.held_until).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}` : ''
  return `${found} ${held?.release_title ?? 'a release'}. It waits${until} before it is downloaded.`
}

/** The toast at the end of a title search job. */
export function jobOutcome(job: Job, kind: 'series' | 'movie'): string {
  if (job.state === 'failed') return job.error ? `The search failed: ${job.error}` : 'The search failed.'
  if (job.state === 'canceled') return 'The search was canceled.'
  const result = isTitleSearchResult(job.result) ? job.result : undefined
  if (!result) return 'Search done.'
  if (kind === 'movie') {
    const grabbed = result.searches.find((s) => s.outcome === 'grabbed')
    if (result.grabbed) return grabbed?.release_title ? `Search done: grabbed ${grabbed.release_title}` : 'Search done: 1 grabbed'
    if (result.held) return heldOutcome('Search done: found', result.searches.find((s) => s.outcome === 'held'))
    if (result.failed) return `Search done: the grab failed${result.searches[0]?.message ? `. ${result.searches[0].message}` : ''}`
    return 'Search done: nothing found'
  }
  if (result.wanted === 0) return 'Search done: no episode is wanted.'
  const parts = [`${result.grabbed} grabbed`, `${result.nothing_found} with nothing found`]
  if (result.held) parts.push(`${result.held} waiting before the download`)
  if (result.failed) parts.push(`${result.failed} failed to grab`)
  return `Search done: ${parts.join(', ')}`
}

type Followed = { id: string; kind: 'series' | 'movie' }
const combineFollowed = (results: { data: Job | undefined; isError: boolean; error: Error | null }[]) =>
  results.map((r) => ({ job: r.data, failed: r.isError ? r.error : undefined }))
const CONTINUES = 'The search continues. Its job is in the admin portal under Jobs.'

/** Starts Search Monitored (a series) or Search Movie, then follows the job in a toast that stays until it ends.
    The follow is the shared job query, so a short network drop does not end it: a failed read is retried first. */
export function useTitleSearch() {
  const toast = useToast()
  const showError = useErrorToast()
  const client = useQueryClient()
  const [followed, setFollowed] = useState<Followed[]>([])
  const announced = useRef(new Set<string>())
  const live = useRef(true)
  const running = useRef(false)

  const finish = useCallback((job: Job, kind: Followed['kind']) => {
    toast(jobOutcome(job, kind))
    void refreshAcquisition(client)
  }, [toast, client])

  const jobs = useQueries({
    queries: followed.map(({ id }) => ({ ...jobQuery(id), refetchInterval: pollActiveJob(searchTiming.pollMs) })),
    combine: combineFollowed,
  })

  useEffect(() => {
    const done = new Set<string>()
    followed.forEach(({ id, kind }, i) => {
      const { job, failed } = jobs[i] ?? {}
      if (announced.current.has(id)) return
      if (job && ENDED.has(job.state)) finish(job, kind)
      else if (failed) showError(failed, "Couldn't read the search's progress")
      else return
      announced.current.add(id)
      done.add(id)
    })
    if (done.size) setFollowed((all) => all.filter((f) => !done.has(f.id)))
  }, [followed, jobs, finish, showError])

  const following = followed.length > 0
  useEffect(() => { running.current = following }, [following])
  useEffect(() => (following ? followSearch() : undefined), [following])

  useEffect(() => {
    live.current = true
    return () => {
      live.current = false
      // React StrictMode runs this cleanup and then the effect again at once: only a hook that stays closed says so.
      queueMicrotask(() => { if (!live.current && running.current) toast(CONTINUES) })
    }
  }, [toast])

  return useCallback(async (kind: Followed['kind'], id: string) => {
    let started: JobStarted
    try {
      started = await searchTitle(kind, id)
      toast(started.promoted
        ? 'A search for this title is already running. Waiting for it to end…'
        : kind === 'series' ? 'Searching for the monitored episodes…' : 'Searching for the movie…', { sticky: true })
    } catch (err) {
      if (isNoProfile(err)) toast(NO_PROFILE)
      else showError(err, "Couldn't start the search")
      return
    }
    jobsChanged(client)
    expectDownloads(client)
    if (ENDED.has(started.state)) return finish(started, kind)
    if (!live.current) return toast(CONTINUES)
    // Moss answers with the same job while it runs, so this may be one whose reads failed before: follow it afresh.
    announced.current.delete(started.id)
    client.setQueryData(jobQuery(started.id).queryKey, started)
    setFollowed((all) => all.some((f) => f.id === started.id) ? all : [...all, { id: started.id, kind }])
  }, [toast, showError, client, finish])
}

/** The toast for an episode's Search. */
export function episodeOutcome(result: EpisodeSearchResult): string {
  switch (result.outcome) {
    case 'grabbed': return `Grabbed ${result.grab?.release_title ?? 'a release'}`
    case 'held': return heldOutcome('Found', result)
    case 'no_results': return 'No releases found'
    case 'nothing_accepted': {
      const top = result.reasons.slice(0, 3).map((r) => `${r.text} (${r.count})`).join(', ')
      return top ? `Nothing Accepted: ${top}` : 'Nothing Accepted'
    }
    default: return 'Every accepted release failed to grab'
  }
}

/** An episode's Search: moss searches and grabs the best release, and answers when it is done. */
export function useEpisodeSearch() {
  const toast = useToast()
  const showError = useErrorToast()
  const client = useQueryClient()
  return useCallback(async (episodeId: string, label: string) => {
    // While it runs, the episode's row says Searching (TitleDetail). A grab shows on the row as its download, so only a
    // search that grabbed nothing says why in a toast.
    try {
      const result = await searchEpisode(episodeId)
      if (result.outcome !== 'grabbed') toast(episodeOutcome(result))
    } catch (err) {
      if (isNoProfile(err)) toast(NO_PROFILE)
      else showError(err, `Couldn't search for ${label}`)
    } finally {
      void refreshAcquisition(client)
    }
  }, [toast, showError, client])
}

/** The body of POST /admin/grabs: the release as moss listed it, and what it is for. */
export function grabBody(release: FoundRelease, target: GrabTarget): GrabInput {
  return {
    indexer_id: release.indexer_id,
    title: release.title,
    guid: release.guid,
    protocol: release.protocol,
    ...(release.download_url ? { download_url: release.download_url } : {}),
    ...(release.magnet_url ? { magnet_url: release.magnet_url } : {}),
    ...(release.info_hash ? { info_hash: release.info_hash } : {}),
    ...(release.info_url ? { info_url: release.info_url } : {}),
    ...(release.size != null ? { size: release.size } : {}),
    quality: release.quality,
    ...(release.custom_formats.length ? { custom_formats: release.custom_formats } : {}),
    ...(release.languages.length ? { languages: release.languages } : {}),
    target,
  }
}

export const sendGrab = (release: FoundRelease, target: GrabTarget) => createGrab(grabBody(release, target))

/** A provider id as a number, or undefined when it is missing or not a number. */
const numberId = (ids: Record<string, string> | undefined, key: string) => {
  const n = Number(ids?.[key])
  return ids?.[key] && Number.isInteger(n) ? n : undefined
}
/** The provider ids moss can match a release with. JSON leaves out the undefined ones. */
const providerIds = (ids: Record<string, string> | undefined, kind: 'movie' | 'episode') => ({
  ...(ids?.imdb ? { imdb_id: ids.imdb } : {}),
  ...(numberId(ids, 'tmdb') !== undefined ? { tmdb_id: numberId(ids, 'tmdb') } : {}),
  ...(kind === 'episode' && numberId(ids, 'tvdb') !== undefined ? { tvdb_id: numberId(ids, 'tvdb') } : {}),
})

/** The grab target for one episode of a series. It names the series row and the episode row, so the import attaches
    to this series and the Download page links back here. */
export function episodeTarget(series: Series, episode: { id: string; season_number: number; number: number; title?: string }): GrabTarget {
  const ids = series.external_ids as Record<string, string> | undefined
  return {
    kind: 'episode',
    library_id: series.library_id,
    title: series.title,
    ...(series.year ? { year: series.year } : {}),
    ...providerIds(ids, 'episode'),
    title_id: series.id,
    season: episode.season_number,
    episodes: [{ id: episode.id, number: episode.number, ...(episode.title ? { title: episode.title } : {}) }],
  }
}

/** The grab target for a film. It names the film row, as `episodeTarget` names the series row. */
export function movieTarget(movie: Movie): GrabTarget {
  const ids = movie.external_ids as Record<string, string> | undefined
  return {
    kind: 'movie',
    library_id: movie.library_id,
    title: movie.title,
    ...(movie.year ? { year: movie.year } : {}),
    ...providerIds(ids, 'movie'),
    title_id: movie.id,
  }
}

/** How many episodes Search Monitored would look for: the aired ones the server does not hold whose series, season and
    episode are monitored. It reads the episode list and the monitoring the page already loads, and is undefined until
    both are there (and for anyone but an administrator, and without acquisition). It does not count episodes held below the profile's cutoff,
    which moss may also search for. */
export function useWantedCount(seriesId: string | undefined): number | undefined {
  const { state } = useAuth()
  const acquisition = useAcquisition()
  const on = acquisition && !!seriesId && state.status === 'signedIn' && state.user.is_admin
  const guide = useQuery({ ...seriesEpisodesQuery(seriesId), enabled: on })
  const flags = useQuery({ ...monitoringQuery(seriesId), enabled: on })
  if (!on || !guide.data || !flags.data) return undefined
  const data = flags.data
  return guide.data.items.filter((e) => e.availability === 'missing' && isWanted(data, e.season_number, e.number)).length
}
