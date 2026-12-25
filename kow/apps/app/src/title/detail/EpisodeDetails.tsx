import { type CSSProperties } from 'react'
import { WatchedIcon, ChevronIcon, DotsIcon, Drawer, HeroActions, HeroButton, HeroMenu, DownloadIcon, OpenPlayerIcon, PlayIcon, RefreshIcon, useAcquisition, type MenuEntry } from '@kow/shared'
import { heroSrc } from '../titleImages'
import { usePosterTint } from '../posterTint'
import { clock, isPartial, resumeAt, type Progress } from '../playback'
import { mainFile, useDownload } from '../titleMore'
import { setWatchedLabel } from '../watchedLabel'
import { EpisodeFacts } from '../EpisodeFacts'
import { useOpenItem } from '../../player/context'
import { usePhoneLayout } from '../../phone/PhoneChrome'
import { type Episode, type EpisodeListItem, type Link, type OwnedEpisode, type Play, type Season, type Series, art, episodeEyebrow, episodeKey, episodePlace, isOwned, left, seasonLabel, seasonName } from './model'
import { useEpisode, useSeason, useWatchedToggle } from './hooks'
import { withSeparator } from './episodeSearches'
import { episodeMeta } from './EpisodeRow'

/** The episode on IMDb (its own id) and on TMDB (the series id and the episode's place). */
export function episodeLinks(series: Series, ep: EpisodeListItem, full?: Episode): Link[] {
  const imdb = full?.external_ids?.imdb
  const tmdb = series.external_ids?.tmdb
  return [
    ...(imdb ? [{ label: 'IMDb', href: `https://www.imdb.com/title/${encodeURIComponent(imdb)}/` }] : []),
    ...(tmdb ? [{ label: 'TMDB', href: `https://www.themoviedb.org/tv/${encodeURIComponent(tmdb)}/season/${ep.season_number}/episode/${ep.number}` }] : []),
  ]
}

/** The episode details at a wide width: a modal in the middle of the window. The still runs edge to edge at the top
    and fades out; the title, "date · length", Play and Watched sit on it. Under it: the full overview, then the
    credits, the file and the links. Previous and Next in its header step through the season and
    select that row in the list. Playing closes the panel first, so the player is not under it. */
export function EpisodeDetails({ items, current, onStep, series, season, progress, play, onClose, rememberReturn, adminEntries }: {
  items: EpisodeListItem[]; current: string; onStep: (key: string) => void; series: Series; season: Season
  progress: Map<string, Progress>; play: Play; onClose: () => void; rememberReturn: (id: string) => void
  /** An administrator's entries for an episode: the searches, and Intro and credits for one with a file (none for anyone else). */
  adminEntries: (ep: EpisodeListItem) => MenuEntry[]
}) {
  const index = items.findIndex((e) => episodeKey(e) === current)
  const ep = items[index]!
  const owned = isOwned(ep)
  const full = useEpisode(ep.id)
  const download = useDownload()
  const p = owned ? progress.get(ep.id) : undefined
  const inPlayer = useOpenItem() === ep.id && !!ep.id // open in the player already: Play would not start it again
  const partial = isPartial(p) && !inPlayer
  const watched = !!p?.watched
  const toggleWatched = useWatchedToggle()
  const title = ep.title || `Episode ${ep.number}`
  const before = items[index - 1]
  const after = items[index + 1]
  const start = (at: number | undefined) => { if (!owned) return; onClose(); play(ep.id, at, title, episodeEyebrow(series.title, season, ep), () => rememberReturn(ep.id)) }
  const toggle = () => { if (owned) toggleWatched(ep.id, p, (ep.runtime_s ?? 0) * 1000, ep.series_id) }
  const forAdmin = adminEntries(ep)
  // More holds what is not a button in the hero: Play from beginning (part watched only), Download, then the administrator's entries.
  const fileDownload = owned ? download(mainFile(ep.files)) : undefined
  const playing: MenuEntry[] = [
    ...(partial ? [{ label: 'Play from beginning', icon: <RefreshIcon />, onSelect: () => start(0) }] : []),
    ...(fileDownload ? [{ label: 'Download', icon: <DownloadIcon />, onSelect: fileDownload }] : []),
  ]
  const more: MenuEntry[] = owned ? (playing.length ? [...playing, ...withSeparator(forAdmin)] : forAdmin) : []
  // The header floats over the picture, so its buttons are glass.
  const actions = (
    <>
      <button type="button" className="icon-btn td-step td-step-back" data-material="control" aria-label="Previous episode" disabled={!before} onClick={() => before && onStep(episodeKey(before))}><ChevronIcon /></button>
      <button type="button" className="icon-btn td-step" data-material="control" aria-label="Next episode" disabled={!after} onClick={() => after && onStep(episodeKey(after))}><ChevronIcon /></button>
    </>
  )
  return (
    <Drawer variant="modal" fade head="float" title={`${episodePlace(season, ep.number)} · ${title}`} onClose={onClose} actions={actions} className="td-details-panel">
      <div className="td-hero">
        <div className="td-hero-art"><div className="td-hero-img" style={{ background: art(episodeKey(ep), heroSrc(ep.still_url ?? ep.thumb_url)) }} /></div>
        <div className="td-hero-txt">
          <p className="td-hero-place">{episodePlace(season, ep.number)}</p>
          <h3 className="td-hero-title">{title}</h3>
          <p className="td-hero-meta">{episodeMeta(ep, owned)}</p>
          {owned ? (
            <HeroActions className="td-hero-acts">
              {ep.playable && (
                <HeroButton primary onClick={() => start(resumeAt(p))}>
                  {inPlayer ? <><OpenPlayerIcon />Open player</> : <><PlayIcon filled />{partial ? 'Resume' : 'Play'}</>}{partial && p && <span className="td-left">{left(p)}</span>}
                </HeroButton>
              )}
              <HeroButton aria-pressed={watched} onClick={toggle}><WatchedIcon on={watched} /><span data-state-text>{setWatchedLabel(watched)}</span></HeroButton>
              {more.length > 0 && <HeroMenu label="More for this episode" items={more}><DotsIcon /></HeroMenu>}
            </HeroActions>
          ) : forAdmin.length > 0 && (
            <HeroActions className="td-hero-acts">
              {forAdmin.flatMap((entry, i) => (typeof entry === 'object' && 'onSelect' in entry
                ? [<HeroButton key={entry.label} primary={i === 0} disabled={entry.disabled} onClick={entry.onSelect}>{entry.icon}{entry.label}</HeroButton>]
                : []))}
            </HeroActions>
          )}
        </div>
      </div>
      {ep.overview && <p className="td-details-d">{ep.overview}</p>}
      <EpisodeFacts credits={full.data} pending={!!ep.id && full.isPending} file={owned ? mainFile(ep.files) : undefined} links={episodeLinks(series, ep, full.data)} />
    </Drawer>
  )
}

/** The episode to watch in a season: one part way through, else the first not yet watched, else the first held. An
    episode that is watched again does not move the place in the season. */
export function seasonCurrent(items: EpisodeListItem[], progress: Map<string, Progress>): OwnedEpisode | undefined {
  const there = items.filter(isOwned)
  return there.find((e) => isPartial(progress.get(e.id)) && !progress.get(e.id)?.watched) ?? there.find((e) => !progress.get(e.id)?.watched) ?? there[0]
}

/** A season's details, opened from the info button on its chip. It is laid out as the episode details are, but marked
    as a season: the panel takes the colour of the season's poster and a large faint season number stands behind the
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
  const meta = [year, `${total} ${total === 1 ? 'episode' : 'episodes'}`, acquisition && total ? (held === total ? 'All downloaded' : `${held} downloaded`) : ''].filter(Boolean).join(' · ')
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
      <button type="button" className="icon-btn td-step td-step-back" data-material="control" aria-label="Previous season" disabled={!before} onClick={() => before && onStep(before.number)}><ChevronIcon /></button>
      <button type="button" className="icon-btn td-step" data-material="control" aria-label="Next season" disabled={!after} onClick={() => after && onStep(after.number)}><ChevronIcon /></button>
    </>
  )
  return (
    <Drawer variant={phone ? 'bottom' : 'modal'} fade={!phone} head="float" title={`${series.title} · ${name}`} onClose={onClose} actions={phone ? undefined : actions} className="td-details-panel td-season-panel">
      <div className="td-season" style={tint ? { '--season-tint': tint } as CSSProperties : undefined}>
      {season.number > 0 && <span className="td-season-num" aria-hidden="true">{season.number}</span>}
      <div className="td-hero" data-drawer-grab={phone || undefined}>
        <div className="td-hero-art"><div className="td-hero-img" data-poster={season.poster_url ? true : undefined} style={{ background: art(series.id, backdrop) }} /></div>
        <div className="td-hero-txt">
          <p className="td-hero-place">{name === seasonLabel(number) ? series.title : `${series.title} · ${seasonLabel(number)}`}</p>
          <h3 className="td-hero-title">{name}</h3>
          <p className="td-hero-meta">{meta}</p>
          {current?.playable && (
            <HeroActions className="td-hero-acts">
              <HeroButton primary onClick={start}>
                {inPlayer ? <><OpenPlayerIcon />Open player</> : <><PlayIcon filled />{partial ? 'Resume' : 'Play'} {episodePlace(season, current.number)}</>}{partial && p && <span className="td-left">{left(p)}</span>}
              </HeroButton>
            </HeroActions>
          )}
        </div>
      </div>
      {progressLine && (
        <div className="td-season-progress">
          <div className="td-season-bar" role="progressbar" aria-label="Episodes watched" aria-valuemin={0} aria-valuemax={aired.length} aria-valuenow={watched}>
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
