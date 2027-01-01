import { useCallback, useEffect, useRef, useState } from 'react'
import { useNavigate, useSearchParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { CalendarIcon, WatchedIcon, DotsIcon, HeroActions, HeroButton, HeroDivider, HeroIconButton, HeroMenu, OpenPlayerIcon, PlayIcon, RefreshIcon, useAuth, useOriginName, ViewSwitch, type MenuEntry } from '@kow/shared'
import { TopBar } from '../home/page/TopBar'
import { useHomeScopes } from '../home/homeScopes'
import { ChromeProvider } from '../home/chrome'
import { tokensChrome } from '../home/TokensChrome'
import { SetItemAnswers } from '../watch-party/roomPlay'
import { useSeriesCalendar } from '../calendar/useCalendarToggle'
import { closeTitle, toggleTitleHero } from './transition'
import { useOpenItem } from '../player/context'
import { useInTitleSheet, useTitleFrame, useTitlePhone } from './titleFrame'
import { ActionRow, LabelledAction, LabelledMenu, PlayLeft, PlayRow } from './LabelledActions'
import { type LoadedTitle } from '../queries/titleCalls'
import { libraryQuery, seriesProgressQuery } from '../queries/titles'
import { isPartial, resumeAt } from './playback'
import { useTitleGlow } from './titleGlow'
import { heroSrc } from './titleImages'
import { SeriesLanguages } from './SeriesLanguages'
import { mainFile, useTitleMore } from './titleMore'
import { setShowWatchedLabel, setWatchedLabel } from './watchedLabel'
import { episodeActivity, useAcquisitionActions, useImportRefresh, useTitleAcquisition } from './acquisition'
import { FilmAcquisition, FilmAcquisitionCard } from './AcquisitionStatus'
import { SheetAcquisition } from './EpisodeStatus'
import './TitleDetail.css'
import { useEpisode, usePlayer, useProgress, useSeriesWatchedToggle, useWatchedToggle } from './detail/hooks'
import { type OwnedEpisode, type Season, episodeEyebrow, left, share } from './detail/model'
import { MovieMenus, MovieSelectors } from './detail/MovieMenus'
import { MoreTitles, MovieDetails, PhoneTitleHeader, TitleHero } from './detail/TitleHeader'
import { SeasonList } from './detail/SeasonList'
import { Tip } from './detail/pieces'

/** Play, My list, watched and more, then (for a movie) the Video, Audio and Subtitles choices on the same row. */
export function TitleDetail({ title, startCollapsed }: { title: LoadedTitle; startCollapsed: boolean }) {
  const page = useRef<HTMLDivElement>(null)
  const phone = useTitlePhone()
  const [collapsedState, setHeroCollapsed] = useState(startCollapsed)
  // A phone has no hero to collapse: one page that scrolls, header first.
  const heroCollapsed = collapsedState && !phone
  useHomeScopes(page)
  useOriginName(title.kind === 'movie' ? 'Movie' : 'Show')
  const info = title.kind === 'movie' ? title.movie : title.series
  const toggleWatched = useWatchedToggle()
  const showWatched = useSeriesWatchedToggle(title.kind === 'series' ? title.series.id : '')
  const { play, player, burn, setBurn, fileId, setFileId, audio, setAudio } = usePlayer(title.kind === 'movie' ? title.movie : undefined)
  const [search] = useSearchParams()
  const focus = useEpisode(search.get('episode') ?? undefined).data
  // Only a series has an episode to reveal: Continue watching scrolls a series down to it, and a movie opens at the top.
  // A collapsed start shows the episode in the season list, so it does not scroll; a phone never starts collapsed.
  const reveal = !(startCollapsed && !phone) && title.kind === 'series' && (search.has('resume') || search.has('episode'))
  const inSheet = useInTitleSheet()
  // The sheet and the tablet's page have the picture itself behind them (td-wash).
  useTitleGlow(inSheet ? undefined : heroSrc(info.backdrop_url ?? info.poster_url))
  const frame = useTitleFrame()
  const lib = useQuery(libraryQuery(info.library_id))
  const navigate = useNavigate()
  // Escape leaves the page, which is Back. An open menu, dialog or text field can keep the key. The episode and
  // hero toggles also use aria-expanded for their inline layout and should still allow Back.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing) return
      if (e.target instanceof Element && e.target.closest('input, textarea, select, video, [contenteditable]')) return
      if (document.querySelector('[aria-expanded="true"]:not(.td-pick, .td-hero-toggle), [role="menu"], [role="dialog"], dialog[open]')) return
      closeTitle(navigate)
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [navigate])

  // The hero's action follows the episode to watch in the season the page opened on, and stays there.
  const [hero, setHero] = useState<{ ep: OwnedEpisode; season: Season; final: boolean }>()
  const onCurrent = useCallback((ep: OwnedEpisode, season: Season, final: boolean) => setHero((h) => (h?.final ? h : { ep, season, final })), [])
  const itemId = title.kind === 'movie' ? title.movie.id : hero?.ep.id
  const movieProgress = useProgress(title.kind === 'movie' ? itemId : undefined).data
  const seriesProgress = useQuery(seriesProgressQuery(title.kind === 'series' ? title.series.id : undefined))
  const progressById = new Map(seriesProgress.data?.items.map((entry) => [entry.episode_id, entry]) ?? [])
  const progress = title.kind === 'movie' ? movieProgress : itemId ? progressById.get(itemId) : undefined
  const movieFile = title.kind === 'movie' ? mainFile(title.movie.files) : undefined
  // An un-probed file plays too: moss probes it when the stream starts.
  const playable = title.kind === 'movie' ? !!movieFile : !!hero
  // A film's download or request (a series shows one per episode, in SeasonList). When the grab goes, the film is
  // read again and Play comes back.
  const filmAcquisition = useTitleAcquisition(title.kind === 'movie' ? info.id : undefined)
  useImportRefresh(info.id, filmAcquisition.data)
  const acqActions = useAcquisitionActions(info.id)
  const filmAcq = title.kind === 'movie' ? episodeActivity(filmAcquisition.data?.items ?? [], null, null, playable) : null
  // Why there is no Play. A film that is on its way shows that instead.
  const noPlay = title.kind === 'series' ? (showWatched.none ? 'No episode of this series is on the server, so there is nothing to play.' : null)
    : !playable && !filmAcq && !filmAcquisition.isLoading ? 'This film has no file on the server, so it cannot be played.' : null
  const code = hero ? `S${hero.season.number}·E${hero.ep.number}` : ''
  // The title is open in the player already (the corner card): Play and From start would not start it again.
  const inPlayer = useOpenItem() === itemId && !!itemId
  const partial = isPartial(progress) && !inPlayer
  const label = inPlayer ? 'Open Player' : title.kind === 'movie' ? 'Play' : `${isPartial(progress) ? 'Resume' : 'Play'} ${code}`
  // A show's check marks every episode; a film's marks the film.
  const watched = title.kind === 'series' ? showWatched.watched : !!progress?.watched
  const toggleHeroWatched = () => title.kind === 'series' ? showWatched.toggle() : itemId && toggleWatched(itemId, progress, durationMs)
  const canToggleWatched = title.kind === 'series' ? showWatched.enabled : !!itemId
  const durationMs = (title.kind === 'movie' ? title.movie.runtime_s : hero?.ep.runtime_s ?? 0) * 1000
  const watchedLabel = title.kind === 'movie' ? setWatchedLabel(watched) : setShowWatchedLabel(watched)
  const { state: auth } = useAuth()
  const admin = auth.status === 'signedIn' && auth.user.is_admin
  // The list is the default each time the page opens (TitlePages keys it by title), so an arrival at one episode, from the
  // calendar, shows it selected. The table opens only when the administrator switches to it.
  const [episodeView, setEpisodeView] = useState<'list' | 'table'>('list')
  // The table is an administrator's view: everyone else sees the list.
  const viewSwitch = title.kind === 'series' && admin ? <ViewSwitch label="Episode View" views={['list', 'table']} value={episodeView} onChange={setEpisodeView} /> : undefined
  // More: the admin title actions first, then the general items (titleMore.tsx). Download saves the version picked in
  // the Version menu, else the one Play starts with.
  const { more, dialogs, openInfo } = useTitleMore({ kind: title.kind, id: info.id, name: info.title, title, fileId, canOpenInfo: false, onDeleted: () => closeTitle(navigate) })

  const calendar = useSeriesCalendar(title.kind === 'series' ? title.series : undefined)
  const calendarLabel = calendar?.on ? 'Remove From Calendar' : 'Add to Calendar'

  const playFrom = (at: number | undefined) => {
    if (!itemId) return
    if (hero) play(itemId, at, hero.ep.title || `Episode ${hero.ep.number}`, episodeEyebrow(info.title, hero.season, hero.ep))
    else play(itemId, at, info.title, info.year ? String(info.year) : undefined)
  }
  const actions = <>
    {filmAcq && !playable && <FilmAcquisition a={filmAcq} admin={admin} actions={acqActions} />}
    {playable && itemId && (
      <HeroButton primary aria-label={title.kind === 'series' ? label : undefined} title={title.kind === 'series' ? label : undefined}
        onClick={() => playFrom(resumeAt(progress))}>
        {inPlayer ? <OpenPlayerIcon /> : <PlayIcon filled />}<span className="td-play-label">{label}</span>{title.kind === 'movie' && partial && progress && <span className="td-left">{left(progress)}</span>}
      </HeroButton>
    )}
    {playable && itemId && partial && <HeroIconButton label="Play From Beginning" tip onClick={() => playFrom(0)}><RefreshIcon /></HeroIconButton>}
    {canToggleWatched && <HeroIconButton label={watchedLabel} tip aria-pressed={watched} onClick={toggleHeroWatched}><WatchedIcon on={watched} /></HeroIconButton>}
    {calendar && <HeroIconButton label={calendarLabel} tip aria-pressed={calendar.on} onClick={calendar.toggle}><CalendarIcon /></HeroIconButton>}
  </>
  const moreAction = more.length > 0 ? <HeroMenu label="More Actions" items={more}><DotsIcon /></HeroMenu> : null
  /** A film that is not here yet, while moss fetches it: its download's actions and its own share one row. */
  const fetching = !playable ? filmAcq : null
  const ownActions = (links: MenuEntry[]) => <>
      {playable && itemId && partial && <LabelledAction label="From Start" name="Play From Beginning" icon={<RefreshIcon />} onClick={() => playFrom(0)} />}
      {canToggleWatched && <LabelledAction label={setWatchedLabel(watched)} name={watchedLabel} icon={<WatchedIcon on={watched} />} pressed={watched} onClick={toggleHeroWatched} />}
      {calendar && <LabelledAction label="Calendar" name={calendarLabel} icon={<CalendarIcon />} pressed={calendar.on} onClick={calendar.toggle} />}
      {title.kind === 'movie' && <MovieMenus movie={title.movie} fileId={fileId} onFile={setFileId} audio={audio} onAudio={setAudio} subtitle={burn} onSubtitle={setBurn} more={[...links, ...more]} />}
      {title.kind === 'series' && more.length > 0 && <LabelledMenu label="More" menuLabel="More Actions" items={more} icon={<DotsIcon />} />}
  </>
  // The phone's header: the Play row, then the labelled icon row (From start when part watched, Watched, a series' Calendar, a movie's Subtitles and Audio, More).
  const phoneActions = <>
    {noPlay && <p className="td-noplay">{noPlay}</p>}
    {fetching && <SheetAcquisition a={fetching} title={info.title} admin={admin} actions={acqActions} others={ownActions} />}
    {playable && itemId && (
      <PlayRow>
        <button type="button" className="btn primary td-ph-play" onClick={() => playFrom(resumeAt(progress))}>
          {inPlayer ? <OpenPlayerIcon /> : <PlayIcon filled />}<span className="td-play-label">{title.kind === 'movie' && partial ? 'Resume' : label}</span>{partial && progress && <>{' '}<PlayLeft share={share(progress)} left={left(progress)} /></>}
        </button>
      </PlayRow>
    )}
    {!fetching && <ActionRow label="Title Actions">{ownActions([])}</ActionRow>}
    {filmAcq && playable && <SheetAcquisition a={filmAcq} title={info.title} admin={admin} actions={acqActions} />}
  </>

  return (
    <ChromeProvider value={tokensChrome}>
      <div ref={page} className={`hm td${phone ? ' td--phone' : ''}${frame}`} data-skin="tokens" data-hero-collapsed={heroCollapsed || undefined}>
        {!inSheet && <TopBar onBack={() => closeTitle(navigate)} />}
        <main>
          {phone ? (
            <PhoneTitleHeader info={info} kind={title.kind} onInfo={openInfo}>{phoneActions}</PhoneTitleHeader>
          ) : <TitleHero info={info} kind={title.kind} library={lib.data?.name} collapsed={heroCollapsed}
            onToggle={(animate) => toggleTitleHero(() => setHeroCollapsed((value) => !value), animate)} more={more} onInfo={openInfo} viewSwitch={viewSwitch}>
            {(collapse) => <>{noPlay && <p className="td-noplay">{noPlay}</p>}{title.kind === 'series' ? (
              <HeroActions className="td-series-actions">
                <div className="td-series-buttons">{actions}</div>
                {collapse}
                <div className="td-series-trailing">
                  {moreAction}
                  <SeriesLanguages id={title.series.id} />
                </div>
              </HeroActions>
            ) : (
              <HeroActions>
                {actions}
                {moreAction}
                <HeroDivider />
                <MovieSelectors movie={title.movie} fileId={fileId} onFile={setFileId} audio={audio} onAudio={setAudio} subtitle={burn} onSubtitle={setBurn} />
              </HeroActions>
            )}</>}
          </TitleHero>}
          {title.kind === 'movie' && (
            <>
              {filmAcq && !phone && <FilmAcquisitionCard a={filmAcq} />}
              <MovieDetails movie={title.movie} />
              <MoreTitles libraryId={info.library_id} selfId={info.id} library={lib.data?.name} />
            </>
          )}
          {dialogs}
          {title.kind === 'series' && <SeasonList series={title.series} progress={progressById} progressPending={seriesProgress.isPending} play={play} onCurrent={onCurrent} focus={focus} reveal={reveal} fillViewport={heroCollapsed} view={episodeView} viewSwitch={viewSwitch} />}
        </main>
      </div>
      {player}
      <Tip />
      <SetItemAnswers />
    </ChromeProvider>
  )
}
