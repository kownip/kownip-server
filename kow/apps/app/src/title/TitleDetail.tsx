// The page of a title, for every title: one that a library holds, and one that none holds. What a title does not have (episodes of its own, a
// file, a request) is left out. TitlePages.tsx gives it the title (useTitle); the season list is detail/SeasonList.tsx.
import { useCallback, useEffect, useRef, useState, type MouseEvent } from 'react'
import { Link, useNavigate, useSearchParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { BackIcon, HeroButton, MinusIcon, MovieIcon, RefreshIcon, SlidersIcon, ViewSwitch, WatchedIcon, getConfig, imageWidthFor, posterSrc, scrollBehavior, useAuth, useOriginName, type MenuEntry, type SearchHit } from '@kow/shared'
import { TopBar } from '../home/page/TopBar'
import { useHomeScopes } from '../home/homeScopes'
import { ChromeProvider } from '../home/chrome'
import { tokensChrome } from '../home/TokensChrome'
import { SetItemAnswers } from '../watch-party/roomPlay'
import { RequestDialog } from '../search/RequestDialog'
import { LibraryNamesake } from '../search/LibraryNamesake'
import { isRequestExists, requestRefusal } from '../search/requests'
import { closeTitle } from './transition'
import { openFound } from './found'
import { useOpenItem } from '../player/context'
import { useInTitleSheet, useTitleFrame, useTitlePhone } from './titleFrame'
import { libraryQuery, seriesProgressQuery } from '../queries/titles'
import { isPartial, resumeAt } from './playback'
import { useTitleGlow } from './titleGlow'
import { heroSrc } from './titleImages'
import { useSeriesLanguages } from './seriesLanguages'
import { mainFile, useTitleMore } from './titleMore'
import { setShowWatchedLabel, setWatchedLabel } from './watchedLabel'
import { episodeActivity, notFoundLine, problemOf, titleArrival, useAcquisitionActions, useImportRefresh, useTitleAcquisition } from './acquisition'
import { useEpisodeStatus } from './EpisodeStatus'
import { useEpisode, usePlayer, useProgress, useSeriesWatchedToggle, useWatchedToggle } from './detail/hooks'
import { type OwnedEpisode, type Season, episodeEyebrow, left } from './detail/model'
import { movieChoices } from './detail/MovieMenus'
import { menuGroups } from './detail/episodeSearches'
import { SeasonList } from './detail/SeasonList'
import { Tip } from './detail/pieces'
import { FactsSection } from './page/FactsSection'
import { LargeButton, arrivalButton, playButton, requestButton, requestMoreButton, requestedButton, requestingButton, waitingButton, type Large } from './page/LargeButton'
import { MoreTitles } from './page/MoreTitles'
import { EpisodeShelf, EpisodesWait, PeopleShelf, PeopleWait, Shelf, SimilarShelf } from './page/Shelves'
import { InPageBar, TitleMenu } from './page/TitleMenu'
import { TitleTop, TitleWash } from './page/TitleTop'
import { TrailerCards, TrailerPlayer, type Trailer } from './page/Trailer'
import type { TitleModel } from './page/useTitle'
import './TitleDetail.css'

/** The card of a trailer (px). */
const TRAILER_W = 290

export function TitleDetail({ title }: { title: TitleModel }) {
  const page = useRef<HTMLDivElement>(null)
  const navigate = useNavigate()
  const phone = useTitlePhone()
  const inSheet = useInTitleSheet()
  const frame = useTitleFrame()
  const { loaded, details, libraryId, main, request, cancel } = title
  const movie = loaded?.kind === 'movie' ? loaded.movie : undefined
  const series = loaded?.kind === 'series' ? loaded.series : undefined
  const info = movie ?? series
  useHomeScopes(page)
  useOriginName(title.series ? 'Show' : 'Movie')
  // The sheet and the tablet's page have the picture itself behind them (td-wash).
  useTitleGlow(inSheet ? undefined : heroSrc(title.pictures[0] ?? title.poster))
  const library = useQuery({ ...libraryQuery(info?.library_id ?? ''), enabled: !!info }).data?.name
  const { state: auth } = useAuth()
  const admin = auth.status === 'signedIn' && auth.user.is_admin

  /* ---- what plays ---- */
  const toggleWatched = useWatchedToggle()
  const showWatched = useSeriesWatchedToggle(series?.id ?? '')
  const { play, player, burn, setBurn, fileId, setFileId, audio, setAudio } = usePlayer(movie)
  const [search] = useSearchParams()
  const focus = useEpisode(search.get('episode') ?? undefined).data
  // The large button follows the episode to watch in the season that the page opened on, and stays there.
  const [hero, setHero] = useState<{ ep: OwnedEpisode; season: Season; final: boolean }>()
  const onCurrent = useCallback((ep: OwnedEpisode, season: Season, final: boolean) => setHero((h) => (h?.final ? h : { ep, season, final })), [])
  const itemId = movie ? movie.id : hero?.ep.id
  const movieProgress = useProgress(movie?.id).data
  const seriesProgress = useQuery(seriesProgressQuery(series?.id))
  const progressById = new Map(seriesProgress.data?.items.map((entry) => [entry.episode_id, entry]) ?? [])
  const progress = movie ? movieProgress : itemId ? progressById.get(itemId) : undefined
  // A file that moss has not read yet plays too: moss reads it when the stream starts.
  const playable = movie ? !!mainFile(movie.files) : !!hero
  // The title is open in the player already (the corner card): Play would not start it again.
  const inPlayer = useOpenItem() === itemId && !!itemId
  const partial = isPartial(progress) && !inPlayer
  const playFrom = (at: number | undefined) => {
    if (!itemId) return
    if (hero) play(itemId, at, hero.ep.title || `Episode ${hero.ep.number}`, episodeEyebrow(title.name, hero.season, hero.ep))
    else play(itemId, at, title.name, title.year ? String(title.year) : undefined)
  }
  // A show's check marks every episode; a film's marks the film.
  const watched = series ? showWatched.watched : !!progress?.watched
  const canWatch = series ? showWatched.enabled : playable
  const markWatched = () => (series ? showWatched.toggle() : itemId && toggleWatched(itemId, progress, (movie?.runtime_s ?? 0) * 1000))

  /* ---- what is on its way ---- */
  const acquisition = useTitleAcquisition(libraryId)
  useImportRefresh(libraryId ?? '', acquisition.data)
  const acqActions = useAcquisitionActions(libraryId ?? '')
  const items = acquisition.data?.items ?? []
  const arrival = !title.playable && loaded ? titleArrival(items) : null
  /** What the status dialog is about: a film's download or its upgrade, and the one thing that a series waits for. */
  const followed = movie ? episodeActivity(items, null, null, playable) : arrival?.count === 1 ? arrival.a : null
  const status = useEpisodeStatus({ a: followed, admin, actions: acqActions, title: title.name, phone })
  const toEpisodes = (e: MouseEvent) => e.currentTarget.closest('main')?.querySelector('.td-list')?.scrollIntoView?.({ block: 'start', behavior: scrollBehavior() })

  /* ---- what can be asked for ---- */
  const [choosing, setChoosing] = useState(false)
  const choose = () => setChoosing(true)
  const choices = title.series ? 'Choose Seasons and Quality…' : 'Choose Quality…'

  const large: Large | null = playable && itemId
    ? playButton({ label: movie ? (partial ? 'Resume' : 'Play') : `${partial ? 'Resume' : 'Play'} S${hero!.season.number}·E${hero!.ep.number}`, aside: partial && progress ? left(progress) : undefined, inPlayer, onPress: () => playFrom(resumeAt(progress)) })
    : title.playable ? waitingButton
      : arrival ? arrivalButton(arrival.a, followed ? status.onStatus : toEpisodes, !!followed)
        : main === 'requested' ? requestedButton(request.done)
          : request.pending ? requestingButton
            : main === 'request' ? requestButton(title.needsLibrary ? choose : request.send, request.busy)
              : main === 'more' ? requestMoreButton(choose)
                : main === 'checking' || (!!libraryId && acquisition.isLoading) ? waitingButton : null
  const reason = arrival && (problemOf(arrival.a) ?? (arrival.a.kind === 'not_found' ? notFoundLine(arrival.a.request) : undefined))
  // Why a library's title has no button.
  const noPlay = large || !loaded ? null : series ? 'No episode of this series is on the server, so there is nothing to play.' : 'This film has no file on the server, so it cannot be played.'

  /* ---- the "…" ---- */
  const more = useTitleMore({ kind: title.series ? 'series' : 'movie', id: libraryId ?? '', name: title.name, title: loaded, fileId, onDeleted: () => closeTitle(navigate) })
  const languages = useSeriesLanguages(title.playable ? series?.id : undefined)
  const asks = !title.asksMore && main !== 'more' && main !== 'request' ? [] : [{ label: main === 'request' ? choices : 'Request More…', icon: <SlidersIcon />, onSelect: choose }]
  // The status of what is followed has the stop of its own request.
  const stoppable = followed?.request && (admin ? followed.kind === 'searching' || followed.kind === 'not_found' : followed.request.mine) ? followed.request.id : undefined
  const cancels: MenuEntry[] = title.groups.filter((g) => g.cancel.some((id) => id !== stoppable)).map((g) => ({
    key: `cancel-${g.key}`, label: g.seasons ? `Cancel Request for ${g.seasons}` : 'Cancel Request', icon: <MinusIcon />, tone: 'danger', disabled: cancel.isPending, onSelect: () => cancel.mutate(g.cancel),
  }))
  const entries = menuGroups(
    [
      ...(playable && partial ? [{ label: 'Play From Beginning', icon: <RefreshIcon />, onSelect: () => playFrom(0) }] : []),
      ...(canWatch ? [{ key: 'watched', label: series ? setShowWatchedLabel(watched) : setWatchedLabel(watched), icon: <WatchedIcon on={watched} />, onSelect: markWatched }] : []),
      ...(libraryId ? more.watching : []),
    ],
    movie && playable ? movieChoices({ movie, fileId, onFile: setFileId, audio, onAudio: setAudio, subtitle: burn, onSubtitle: setBurn }) : languages,
    [...asks, ...cancels],
    status.menu,
    libraryId ? more.managing : [],
    libraryId ? more.about : [],
  )
  const barMenu = <TitleMenu bar items={entries} />

  /* ---- trailers ---- */
  const trailers = details?.trailers ?? []
  const [trailer, setTrailer] = useState<Trailer | null>(null)
  const trailerButton = useRef<HTMLDivElement>(null)
  const closedTrailer = useRef(false)
  const playTrailer = (t: Trailer) => { setTrailer(t); page.current?.querySelector('main')?.scrollIntoView?.({ block: 'start' }) }
  const closeTrailer = () => { closedTrailer.current = true; setTrailer(null) }
  useEffect(() => {
    if (trailer || !closedTrailer.current) return
    closedTrailer.current = false
    trailerButton.current?.querySelector('button')?.focus()
  }, [trailer])

  // Escape ends the trailer, then leaves the page (Back). An open menu, dialog or text field can keep the key.
  const playing = !!trailer
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing) return
      if (e.target instanceof Element && e.target.closest('input, textarea, select, video, [contenteditable]')) return
      if (document.querySelector('[aria-haspopup][aria-expanded="true"], [role="menu"]')) return
      const over = [...document.querySelectorAll('[role="dialog"], dialog[open]')].some((el) => !page.current || !el.contains(page.current))
      if (over) return
      if (playing) { e.preventDefault(); closeTrailer() }
      else if (!inSheet) closeTitle(navigate)
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [navigate, playing, inSheet])

  // The list is the default each time the page opens (TitlePages keys it by title), so an arrival at one episode, from the calendar, shows it
  // selected. The table is an administrator's view.
  const [episodeView, setEpisodeView] = useState<'list' | 'table'>('list')
  const openSimilar = (hit: SearchHit) => openFound(navigate, hit)
  const id = title.id

  return (
    <ChromeProvider value={tokensChrome}>
      <div ref={page} className={`hm td${phone ? ' td--phone' : ''}${frame}`} data-skin="tokens" aria-busy={(!loaded && !title.row) || undefined}>
        {inSheet ? <InPageBar>{barMenu}</InPageBar> : <TopBar onBack={() => closeTitle(navigate)} actions={barMenu} />}
        {inSheet && <TitleWash title={title} />}
        <main>
          {trailer && <TrailerPlayer trailers={trailers} playing={trailer} onPlay={setTrailer} onClose={closeTrailer} />}
          <TitleTop title={title} hidden={playing} top={phone ? undefined : <>
            <button type="button" className="td-back quiet" data-material="control" onClick={() => closeTitle(navigate)}><BackIcon /><span>Back</span></button>
            {info && library && <Link className="td-crumb-link" to={`/library/${encodeURIComponent(info.library_id)}`}>{library}</Link>}
          </>}>
            <div className="big-row">
              {large && <LargeButton large={large} />}
              {trailers[0] && <div ref={trailerButton}><HeroButton aria-label="Watch Trailer" onClick={() => playTrailer(trailers[0]!)}><MovieIcon /><span>Trailer</span></HeroButton></div>}
              <span className="big-end"><TitleMenu items={entries} /></span>
            </div>
            <div className="tt-under">
              {/* "Already requested" is said by the quiet line, which the refusal reads again. */}
              {request.error && !isRequestExists(request.error) && <p className="tt-error" role="alert">{requestRefusal(request.error)}</p>}
              {cancel.isError && <p className="tt-error" role="alert">{requestRefusal(cancel.error)}</p>}
              {reason && <p className="tt-error" data-tone={arrival!.a.kind === 'not_found' ? 'quiet' : undefined}>{reason}</p>}
              {noPlay && <p>{noPlay}</p>}
              {title.quiet.length > 0 && <p role="status">{title.quiet.join(' ')}</p>}
              {title.namesake && <LibraryNamesake hit={title.namesake} />}
            </div>
          </TitleTop>
          {series ? (
            <SeasonList series={series} progress={progressById} progressPending={seriesProgress.isPending} play={play} onCurrent={onCurrent} focus={focus}
              reveal={search.has('resume') || search.has('episode')} view={episodeView}
              viewSwitch={admin ? <ViewSwitch label="Episode View" views={['list', 'table']} value={episodeView} onChange={setEpisodeView} /> : undefined} />
          ) : title.series && !libraryId && id && title.seasons.length > 0 ? <EpisodeShelf id={id} seasons={title.seasons} />
            : title.series && !title.settled && <EpisodesWait />}
          {trailers.length > 1 && !playing && (
            // A picture of the title, not YouTube's still: YouTube hears nothing before a trailer plays.
            <Shelf name="Trailers"><TrailerCards trailers={trailers} picture={(_, i) => posterSrc(title.pictures[(i + 1) % title.pictures.length], getConfig().apiBase, imageWidthFor(TRAILER_W))} onPlay={playTrailer} /></Shelf>
          )}
          {details ? <PeopleShelf details={details} /> : !title.settled && <PeopleWait />}
          {title.detailsFailed && <p className="tt-none" role="alert">The cast and the facts could not be loaded.</p>}
          <FactsSection title={title} fileId={fileId} audio={audio} />
          {movie && <MoreTitles libraryId={movie.library_id} selfId={movie.id} library={library} />}
          {id && <SimilarShelf id={id} onOpen={openSimilar} />}
          {libraryId && more.dialogs}
          {status.dialogs}
          {choosing && id && <RequestDialog metadataId={id} title={title.name} onClose={() => setChoosing(false)} />}
        </main>
      </div>
      {player}
      <Tip />
      <SetItemAnswers />
    </ChromeProvider>
  )
}
