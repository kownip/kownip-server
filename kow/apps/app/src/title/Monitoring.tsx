import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useAcquisition, useAuth, useErrorToast } from '@kow/shared'
import { monitoringQuery, setEpisodesMonitored, setSeasonMonitored, type SeriesMonitoring } from '../queries/titleAdmin'

/** moss's rule: search wants an episode only when the series, its season and the episode are all monitored. An episode
    that the flags do not hold has no row in the library (moss adds the rows of a new series after the series), so search
    does not look for it. */
export function isWanted(data: SeriesMonitoring, seasonNumber: number, number: number): boolean {
  const e = data.episodes.find((x) => x.season === seasonNumber && x.number === number)
  const s = data.seasons.find((x) => x.number === seasonNumber)
  return data.monitored && !!s?.monitored && !!e?.monitored
}

/** The monitored flags of a series, to dim the rows that search does not want. For an administrator of a server with
    acquisition only: for anyone else `on` is false and nothing is loaded. The Monitoring dialog (MonitoringDialog.tsx) changes the flags. */
export function useSeriesMonitoring(seriesId: string) {
  const { state } = useAuth()
  const acquisition = useAcquisition()
  const on = acquisition && state.status === 'signedIn' && state.user.is_admin
  const query = useQuery({ ...monitoringQuery(seriesId), enabled: on })
  const data = on ? query.data : undefined

  const episode = (seasonNumber: number, number: number) => data?.episodes.find((e) => e.season === seasonNumber && e.number === number)
  /** moss's rule: search wants an episode only when the series, its season and the episode are all monitored.
      True when the flags are not known. */
  const wanted = (seasonNumber: number, number: number) => !data || isWanted(data, seasonNumber, number)

  /** Which flag leaves the episode out of search, or undefined when search wants it (or the flags are not known). */
  const off = (seasonNumber: number, number: number): 'series' | 'season' | 'episode' | undefined => {
    if (!data) return undefined
    if (!data.monitored) return 'series'
    if (data.seasons.find((x) => x.number === seasonNumber)?.monitored === false) return 'season'
    return episode(seasonNumber, number)?.monitored === false ? 'episode' : undefined
  }

  return { on, series: !!data?.monitored, episode, wanted, off }
}

/** Turns the flag of one or more episodes of a season on or off, as the Monitoring dialog does: turning an episode on
    turns its season on too, or search would still skip it. The rows change at once; an error puts them back and shows a toast. */
export function useEpisodeMonitorToggle(seriesId: string) {
  const client = useQueryClient()
  const showError = useErrorToast()
  const key = monitoringQuery(seriesId).queryKey
  return async (seasonNumber: number, numbers: readonly number[], monitored: boolean) => {
    // A read that is on its way has the flags from before the change, and would put them back.
    await client.cancelQueries({ queryKey: key })
    const before = client.getQueryData(key)
    const eps = new Set(before?.episodes.filter((e) => e.season === seasonNumber && numbers.includes(e.number)))
    if (!before || eps.size === 0) return
    const season = monitored ? before.seasons.find((s) => s.number === seasonNumber && !s.monitored) : undefined
    client.setQueryData(key, {
      ...before,
      seasons: before.seasons.map((s) => (s === season ? { ...s, monitored: true } : s)),
      episodes: before.episodes.map((e) => (eps.has(e) ? { ...e, monitored } : e)),
    })
    try {
      if (season) await setSeasonMonitored(season.id, true)
      await setEpisodesMonitored({ ids: [...eps].map((e) => e.id), monitored })
    } catch (err) {
      client.setQueryData(key, before)
      showError(err, "Couldn't change the monitoring")
    } finally {
      await client.invalidateQueries({ queryKey: key })
    }
  }
}

export type Monitoring = ReturnType<typeof useSeriesMonitoring>
