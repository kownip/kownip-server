import { type CSSProperties } from 'react'
import { ChevronIcon, Drawer, HeroActions, HeroButton, OpenPlayerIcon, PlayIcon, useAcquisition } from '@kow/shared'
import { heroSrc } from '../titleImages'
import { usePosterTint } from '../posterTint'
import { clock, isPartial, resumeAt, type Progress } from '../playback'
import { EpisodeFacts } from '../EpisodeFacts'
import { useOpenItem } from '../../player/context'
import { usePhoneLayout } from '../../phone/PhoneChrome'
import { type Episode, type EpisodeListItem, type Link, type OwnedEpisode, type Play, type Season, type Series, art, episodeEyebrow, episodePlace, isOwned, left, seasonLabel, seasonName } from './model'
import { useSeason } from './hooks'

/** The episode on IMDb (its own id) and on TMDB (the series id and the episode's place). */
export function episodeLinks(series: Series, ep: EpisodeListItem, full?: Episode): Link[] {
  const imdb = full?.external_ids?.imdb
  const tmdb = series.external_ids?.tmdb
  return [
    ...(imdb ? [{ label: 'IMDb', href: `https://www.imdb.com/title/${encodeURIComponent(imdb)}/` }] : []),
    ...(tmdb ? [{ label: 'TMDB', href: `https://www.themoviedb.org/tv/${encodeURIComponent(tmdb)}/season/${ep.season_number}/episode/${ep.number}` }] : []),
  ]
}

/** The episode to watch in a season: one part way through, else the first not yet watched, else the first held. An
    episode that is watched again does not move the place in the season. */
export function seasonCurrent(items: EpisodeListItem[], progress: Map<string, Progress>): OwnedEpisode | undefined {
  const there = items.filter(isOwned)
  return there.find((e) => isPartial(progress.get(e.id)) && !progress.get(e.id)?.watched) ?? there.find((e) => !progress.get(e.id)?.watched) ?? there[0]
}

/** A season's details, opened from the info button on its chip. The panel takes the colour of the season's poster and a large faint season number stands behind the
    title. The poster at the top (else the series backdrop) carries the series name, the season's name, "year · episodes ·
    downloaded" and Play; below it how much of the season is watched, then the season's overview, its cast (the series'
    cast for a season the library does not hold, which has no credits of its own) and the links. Previous and Next in its
    header step through the seasons and select that chip. On a phone it is a bottom sheet, as the episode
    sheet is (grab bar, the X at the top left), with no stepping: the chips on the page choose the season. */
export function SeasonDetails({ series, seasons, number, episodes, progress, play, onStep, onClose, rememberReturn }: {
  series: Series; seasons: Season[]; number: number; episodes: EpisodeListItem[]; progress: Map<string, Progress>; play: Play
  onStep: (number: number) => void; onClose: () => void; rememberReturn: (season: number, id: string) => void
}) {
  const phone = usePhoneLayout()
  const index = seasons.findIndex((s) => s.number === number)
  const season = seasons[index]!
  const before = seasons[index - 1]
  const after = seasons[index + 1]
  const items = episodes.filter((e) => e.season_number === number)
  const current = seasonCurrent(items, progress)
  const p = current ? progress.get(current.id) : undefined
  const inPlayer = useOpenItem() === current?.id && !!current
  const partial = isPartial(p) && !inPlayer
  const name = seasonName(season)
  const aired = items.filter((e) => e.availability !== 'unaired')
  const total = season.episode_count
  const acquisition = useAcquisition()
  const held = season.available_count
  const year = season.air_date ? season.air_date.slice(0, 4) : ''
  const meta = [year, `${total} ${total === 1 ? 'episode' : 'episodes'}`, acquisition && total ? (held === total ? 'All Downloaded' : `${held} downloaded`) : ''].filter(Boolean).join(' · ')
  const start = () => {
    if (!current?.playable) return
    onClose()
    play(current.id, resumeAt(p), current.title || `Episode ${current.number}`, episodeEyebrow(series.title, season, current), () => rememberReturn(number, current.id))
  }
  const tmdb = series.external_ids?.tmdb
  const links: Link[] = tmdb ? [{ label: 'TMDB', href: `https://www.themoviedb.org/tv/${encodeURIComponent(tmdb)}/season/${number}` }] : []
  // TMDB has posters for seasons, no backdrops: the season's poster is the picture, else the series backdrop.
  const backdrop = heroSrc(season.poster_url ?? series.backdrop_url ?? series.poster_url)
  const tint = usePosterTint(backdrop)
  // The season route has the season's own credits. A season only the guide lists has none (null): show the series'.
  const stored = useSeason(series, number)
  const credits = stored.data ?? (stored.data === null ? series : undefined)
  // Watched so far, of the aired episodes, and the time the rest take (less what is already seen of a part-watched one).
  const watched = aired.filter((e) => e.id && progress.get(e.id)?.watched).length
  const restMs = aired.reduce((ms, e) => {
    const q = e.id ? progress.get(e.id) : undefined
    return q?.watched ? ms : ms + Math.max(0, (e.runtime_s ?? 0) * 1000 - (isPartial(q) ? q.position_ms : 0))
  }, 0)
  const toGo = aired.length - watched
  const progressLine = !aired.length ? '' : toGo === 0 ? `All ${aired.length} watched`
    : [`${watched} of ${aired.length} watched`, `${toGo} to go`, restMs >= 60_000 ? `${clock(restMs)} left` : ''].filter(Boolean).join(' · ')
  const actions = (
    <>
      <button type="button" className="icon-btn td-step td-step-back" data-material="control" aria-label="Previous Season" disabled={!before} onClick={() => before && onStep(before.number)}><ChevronIcon /></button>
      <button type="button" className="icon-btn td-step" data-material="control" aria-label="Next Season" disabled={!after} onClick={() => after && onStep(after.number)}><ChevronIcon /></button>
    </>
  )
  return (
    <Drawer variant={phone ? 'bottom' : 'modal'} fade={!phone} head="float" title={`${series.title} · ${name}`} onClose={onClose} actions={phone ? undefined : actions} className="td-details-panel td-season-panel">
      <div className="td-season" style={tint ? { '--season-tint': tint } as CSSProperties : undefined}>
      {season.number > 0 && <span className="td-season-num" aria-hidden="true">{season.number}</span>}
      <div className="td-hero">
        <div className="td-hero-art"><div className="td-hero-img" data-poster={season.poster_url ? true : undefined} style={{ background: art(series.id, backdrop) }} /></div>
        <div className="td-hero-txt">
          <p className="td-hero-place">{name === seasonLabel(number) ? series.title : `${series.title} · ${seasonLabel(number)}`}</p>
          <h3 className="td-hero-title">{name}</h3>
          <p className="td-hero-meta">{meta}</p>
          {current?.playable && (
            <HeroActions className="td-hero-acts">
              <HeroButton primary onClick={start}>
                {inPlayer ? <><OpenPlayerIcon />Open Player</> : <><PlayIcon filled />{partial ? 'Resume' : 'Play'} {episodePlace(season, current.number)}</>}{partial && p && <span className="td-left">{left(p)}</span>}
              </HeroButton>
            </HeroActions>
          )}
        </div>
      </div>
      {progressLine && (
        <div className="td-season-progress">
          <div className="td-season-bar" role="progressbar" aria-label="Episodes Watched" aria-valuemin={0} aria-valuemax={aired.length} aria-valuenow={watched}>
            <i style={{ width: `${(watched / aired.length) * 100}%` }} />
          </div>
          <p>{progressLine}</p>
        </div>
      )}
      {season.overview && <p className="td-details-d">{season.overview}</p>}
      <EpisodeFacts credits={credits} what="season" pending={stored.isPending} failed={stored.isError && stored.data === undefined} links={links} />
      </div>
    </Drawer>
  )
}
