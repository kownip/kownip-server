// The title's information modal: a film or series that no library holds (from a search result, the header's Search or
// `#/discover/:id`), or one a library holds (a search result in a library, the title page's clearart and its Get Info).
// The backdrop fills the panel. On it, low, stand the title (its logo when it has one), its rating, length and genres, what it is
// about and the buttons; a title without a backdrop has its poster beside them. Under them are the cast, the key crew and the
// seasons, a table
// of facts with links out (at the side when the panel is wide), and the whole crew folded. The panel takes the poster's colour. The stored row
// shows at once; what the provider says beyond it (the backdrop, the cast, the seasons) fills in when it arrives. A
// title that nobody asked for and no library can play has two actions: Quick request (only `metadata_id`, so moss takes
// every default and searches now) and Request…, which opens the Request dialog. Neither waits for the provider. What the
// card says and offers comes from the title's state (requests.ts): the caller's requests by season, each with Cancel;
// that others asked (never who); Request more… for the seasons that are left. A library row that has something to play
// reads "In your library."; Open leads to the title page of any row, and there is none on that page itself
// (`canOpen={false}`). A title with no library of its kind open to the caller has no request buttons: the state line
// says why.
import { Fragment, useEffect, useState, type CSSProperties, type MouseEvent } from 'react'
import { Link } from 'react-router'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Collapse, Drawer, FoldToggle, HeroActions, HeroButton, PlayIcon, getConfig, imageWidthFor, posterSrc, SkeletonBar, titleDetailsQuery, titleMetadataQuery, usePhoneLayout, useAcquisition, type SearchHit, type components } from '@kow/shared'
import { becauseText } from '../discover/because'
import { CrewFolds, EpisodeFacts, Fold } from '../title/EpisodeFacts'
import { episodeCredits } from '../title/episodeCredits'
import { isHeldSeason, seasonsText } from '../title/detail/model'
import { heroSrc, logoSrc } from '../title/titleImages'
import { usePosterTintState } from '../title/posterTint'
import { LibraryNamesake } from './LibraryNamesake'
import { RequestDialog } from './RequestDialog'
import { TrailerPlayer, type Trailer } from './Trailer'
import { isRequestExists, openRequests, requestGroups, requestOffer, requestRefusal, seasonFacts, seasonName, useCreateRequest, useNoLibraryReason, useRequestInFlight } from './requests'
import { cancelRequest, myRequestsQuery, requestOptionsQuery } from '../queries/requests'
import { seasonQuery, titleQuery } from '../queries/titles'
// The hero's own CSS (TitleDetail.css) is always loaded: App.tsx imports the title page.
import './RequestCard.css'

type Title = components['schemas']['TitleMetadata']
type Credit = components['schemas']['Credit']
type Season = NonNullable<components['schemas']['TitleDetails']['seasons']>[number]

/** The most other names the facts list; a title with more lists none. */
const MAX_NAMES = 4
/** The most seasons that show at once; more are folded. */
const MAX_SEASONS = 12
/** The poster's widest drawn width (px): 168 on a desktop. */
const POSTER_W = 168
/** A season's poster, in its unfolded details (px). */
const SEASON_POSTER_W = 92
/** The most people the key crew names. */
const MAX_CREW = 6
/** The jobs the key crew shows, the first first. */
const KEY_JOBS = ['Creator', 'Director', 'Screenplay', 'Writer', 'Novel', 'Story', 'Producer', 'Executive Producer', 'Original Music Composer']

/** "2h 15m", or "48m". */
function formatRuntime(seconds: number | undefined): string | undefined {
  if (!seconds) return undefined
  const m = Math.round(seconds / 60)
  return m >= 60 ? `${Math.floor(m / 60)}h${m % 60 ? ` ${m % 60}m` : ''}` : `${m}m`
}

/** A language code ("ja") as its English name, or the code when the browser does not know it. */
function languageName(code: string | undefined): string | undefined {
  if (!code) return undefined
  try { return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code } catch { return code }
}

/** "February 18, 2017" from an ISO date, or the text as it is. */
function longDate(iso: string | undefined): string | undefined {
  if (!iso) return undefined
  const d = new Date(`${iso.slice(0, 10)}T00:00:00Z`)
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString('en-US', { year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC' })
}

/** The facts table beside the overview, as label and value. What is not known is left out. */
function titleFacts(t: Title): [string, string][] {
  const series = t.kind === 'series'
  const makers = series ? t.networks : t.production_companies
  const maker = series ? 'Network' : 'Studio'
  const names = [...new Set(t.aliases.map((a) => a.text))].filter((a) => a !== t.title && a !== t.original_title)
  const rows: [string, string | undefined][] = [
    ['Original Title', t.original_title === t.title ? undefined : t.original_title],
    ['Status', t.status],
    [series ? 'First Air Date' : 'Release Date', longDate(t.date)],
    [series ? 'Episode Runtime' : 'Runtime', formatRuntime(t.runtime_s)],
    ['Original Language', languageName(t.original_language)],
    [makers.length > 1 ? `${maker}s` : maker, makers.slice(0, 3).join(', ')],
    ['Other Names', names.length > MAX_NAMES ? undefined : names.join(', ')],
  ]
  return rows.filter((row): row is [string, string] => !!row[1])
}

/** The key crew, as job and names: the creators, directors and writers first, at most MAX_CREW jobs. */
function keyCrew(crew: Credit[] = []): [string, string][] {
  const jobs = new Map<string, string[]>()
  for (const job of KEY_JOBS) {
    const names = [...new Set(crew.filter((c) => c.job === job).map((c) => c.name))]
    if (names.length) jobs.set(job === 'Writer' && names.length > 1 ? 'Writers' : job, names.slice(0, 2))
  }
  return [...jobs].slice(0, MAX_CREW).map(([job, names]) => [job, names.join(', ')])
}

/** The last address given whose picture has loaded, so the art never goes blank while the next one loads, and whether
    the current address is done (loaded or failed). */
function useLoaded(src: string | undefined): { src?: string; done: boolean } {
  const [loaded, setLoaded] = useState<string>()
  const [finished, setFinished] = useState<string>()
  useEffect(() => {
    if (!src) return
    const img = new Image()
    img.onload = () => { setLoaded(src); setFinished(src) }
    img.onerror = () => setFinished(src)
    img.src = src
    return () => { img.onload = null; img.onerror = null }
  }, [src])
  return { src: loaded, done: !src || finished === src }
}

/** How long the card waits for its pictures, tint and library check before it shows what it has (ms). */
const CARD_WAIT = 1000

/** The cast strip before it comes: the strip's own boxes, so it has the strip's height at every width. */
function CastSkeleton({ what }: { what: string }) {
  return (
    <div className="ef" aria-busy="true" aria-label={`Loading ${what} details`}>
      <div className="ef-sec ef-strip-sec" aria-hidden="true">
        <div className="ef-strip rqc-cast-sk">
          <section>
            <h4><SkeletonBar width="36px" /></h4>
            <ul>{Array.from({ length: 7 }, (_, i) => <li key={i}><i className="avatar-disc" /><b><SkeletonBar width="70%" /></b><span><SkeletonBar width="50%" /></span></li>)}</ul>
          </section>
        </div>
      </div>
    </div>
  )
}

/** The most of a season's cast that its details name. */
const MAX_SEASON_CAST = 6

/** One season: its name and facts, and under them, unfolded, when it started, its overview and, for a season that the
    library has files of (`seriesId`), its poster, how much of it is here and its cast. They are asked for at the first
    unfold. A season with nothing more to say does not unfold. */
function SeasonRow({ season, seriesId }: { season: Season; seriesId?: string }) {
  const [open, setOpen] = useState(false)
  const [opened, setOpened] = useState(false)
  const stored = useQuery({ ...seasonQuery(seriesId ?? '', season.number), enabled: opened && !!seriesId }).data
  const name = seasonName(season)
  const head = <><b>{name}</b><span>{seasonFacts(season)}</span></>
  const overview = season.overview || stored?.overview
  const airDate = season.air_date || stored?.air_date
  if (!overview && !airDate && !seriesId) return <li><p className="rqc-season">{head}</p></li>
  const total = season.episode_count ?? stored?.episode_count
  const cast = stored ? episodeCredits(stored.cast).cast.slice(0, MAX_SEASON_CAST).map((p) => p.name).join(', ') : ''
  const poster = posterSrc(stored?.poster_url, getConfig().apiBase, imageWidthFor(SEASON_POSTER_W))
  const rows = [
    ['First Aired', longDate(airDate)],
    ['Episodes', total ? String(total) : undefined],
    ['In Your Library', stored ? `${stored.available_count} of ${stored.episode_count}` : undefined],
    ['Cast', cast],
  ].filter((row): row is [string, string] => !!row[1])
  return (
    <li>
      <FoldToggle open={open} label={`${open ? 'Hide' : 'Show'} ${name}`} onToggle={() => { setOpen(!open); setOpened(true) }} className="rqc-season">{head}</FoldToggle>
      <Collapse open={open}>
        <div className="rqc-season-in">
          {poster && <img src={poster} alt="" width={SEASON_POSTER_W} />}
          {overview && <p>{overview}</p>}
          <dl>{rows.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>
        </div>
      </Collapse>
    </li>
  )
}

/** `held`: the numbers of the seasons that the library series `seriesId` has files of. moss has no details of another one. */
function Seasons({ seasons, seriesId, held }: { seasons: Season[]; seriesId?: string; held: ReadonlySet<number> }) {
  const list = (
    <ul className="rqc-seasons">
      {seasons.map((s) => <SeasonRow key={s.number} season={s} seriesId={held.has(s.number) ? seriesId : undefined} />)}
    </ul>
  )
  if (seasons.length > MAX_SEASONS) return <div className="ef-folds"><Fold title="Seasons" summary={String(seasons.length)}>{list}</Fold></div>
  return <section className="rqc-sec" aria-label="Seasons"><h4>Seasons</h4>{list}</section>
}

export function RequestCard({ hit, match, libraryItem, canOpen = true, onClose, onOpen = onClose }: {
  hit: Pick<SearchHit, 'id' | 'kind' | 'title' | 'year' | 'poster_url' | 'library_namesake'>
  /** How close the title is to what the person watches, and the watched titles that lead to it. Only Discover knows it. */
  match?: components['schemas']['DiscoverMatch']
  /** `hit.id` is a library film or series, not a metadata row. The modal reads the row it is linked to. */
  libraryItem?: boolean
  /** A title in a library has Open, which goes to its page. The title's own page sets this to false. */
  canOpen?: boolean
  onClose: () => void
  /** Open was pressed. The card closes, so that Back from the title leads to what is under the card: on a phone that page stays
      mounted under the title. A card with an address of its own stays. */
  onOpen?: () => void
}) {
  const phone = usePhoneLayout()
  const queryClient = useQueryClient()
  // A library title is linked to a metadata row; an unmatched one has none, and the modal shows what the hit knows.
  const library = useQuery({ ...titleQuery(hit.id), enabled: !!libraryItem })
  const linked = library.data ? (library.data.kind === 'movie' ? library.data.movie : library.data.series).metadata_id : undefined
  const metadataId = libraryItem ? linked : hit.id
  const meta = useQuery(titleMetadataQuery(metadataId))
  const details = useQuery({ ...titleDetailsQuery(metadataId ?? ''), enabled: !!metadataId })
  const acquisition = useAcquisition()
  const mine = useQuery({ ...myRequestsQuery(), enabled: acquisition })
  // Which libraries can take the title, and which seasons they have: asked with the rest, so the buttons do not wait
  // for one call after another. The Request dialog reads the same answer.
  const options = useQuery({ ...requestOptionsQuery(metadataId ?? ''), enabled: !!metadataId && acquisition })
  const noLibrary = useNoLibraryReason(options.data)
  const quick = useCreateRequest(metadataId ?? '')
  const inFlight = useRequestInFlight(metadataId ?? '')
  const [granular, setGranular] = useState(false)
  const [playing, setPlaying] = useState<Trailer | null>(null)
  const t: Title | undefined = details.data ?? meta.data
  // The poster that was clicked stays: the provider's (in the details) is often another picture, and a swap when they
  // arrive reads as a flicker. The provider's shows only when the hit has none.
  const posterUrl = posterSrc(hit.poster_url ?? t?.poster_url, getConfig().apiBase, imageWidthFor(POSTER_W))
  const posterImage = useLoaded(posterUrl)
  const poster = posterImage.src
  const tintState = usePosterTintState(poster)
  const backdropImage = useLoaded(heroSrc(details.data?.backdrop_url))
  const backdrop = backdropImage.src
  const logoImage = useLoaded(logoSrc(details.data?.logo_url))
  // The band (the blurred poster, the backdrop over it) and the panel's tint show together, in one fade, once each has
  // come or failed, or after CARD_WAIT, whichever is first. Each showing on its own arrival made the top of the panel
  // change brightness two or three times while it loaded. What comes after the wait still fades in over what is there.
  const [waited, setWaited] = useState(false)
  useEffect(() => { const timer = window.setTimeout(() => setWaited(true), CARD_WAIT); return () => window.clearTimeout(timer) }, [])
  // An unmatched library title has no details to wait for.
  const detailsSettled = metadataId ? !details.isPending : !libraryItem || !library.isPending
  const artReady = posterImage.done && (!poster || tintState.done) && detailsSettled && backdropImage.done && logoImage.done
  const artShown = artReady || waited
  // With a backdrop the poster would show the title twice. Its place is not drawn before that is known.
  const withPoster = artShown && !backdrop
  const logo = artShown ? logoImage.src : undefined
  const tint = artShown ? tintState.color : undefined
  const name = t?.title ?? hit.title
  const series = (t?.kind ?? hit.kind) === 'series'
  const groups = requestGroups(openRequests(mine.data?.items, metadataId ?? ''))
  const cancel = useMutation({
    mutationFn: (ids: string[]) => Promise.all(ids.map(cancelRequest)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: myRequestsQuery().queryKey }),
  })

  if (granular && metadataId) return <RequestDialog metadataId={metadataId} title={name} onClose={() => setGranular(false)} />

  // The stored row says which libraries hold the title and whether there is something to play: a request reads it again
  // (recordCreated), the details stay as they are.
  const rows = meta.data?.library_items.filter((i) => i.kind !== 'episode') ?? []
  const row = libraryItem ? rows.find((i) => i.id === hit.id) : rows.find((i) => i.playable) ?? rows[0]
  // A library title with no metadata row is one a scan found: it has its files.
  const playable = rows.some((i) => i.playable) || (!!libraryItem && !metadataId && !library.isPending)
  const openId = libraryItem ? hit.id : row?.id
  const librarySeasons = library.data?.kind === 'series' ? library.data.series.seasons : options.data?.libraries.find((l) => l.id === row?.library_id)?.seasons
  const heldSeasons = new Set(librarySeasons?.filter(isHeldSeason).map((s) => s.number))
  // The library check holds the buttons back, so they do not show and then go. A check that failed once or takes
  // long does not: moss refuses a request that cannot go anywhere.
  const checkingLibraries = options.isLoading && options.failureCount === 0 && !waited
  const loading = !playable && ((!!libraryItem && library.isPending) || (!!metadataId && meta.isPending) || mine.isLoading || checkingLibraries)
  const { offer, others } = requestOffer({ data: mine.data, metadataId: metadataId ?? '', series, options: options.data, playable })
  // What the title is, then what was asked for.
  const lines = playable ? ['In your library.', ...groups.map((g) => g.text), others]
    : groups.length > 0 ? [...groups.map((g) => g.text), others]
      : loading ? ['Checking your library…']
        : [`Not in your library. ${noLibrary ?? others ?? 'Not requested.'}`]
  const state = playable ? 'available' : groups.length > 0 || (offer === 'none' && others) ? 'requested' : 'none'
  // Buttons that are still unsure keep their place unseen. A title that plays shows none until it is sure.
  const hidden = loading
  const asks = acquisition && !!metadataId && (hidden ? groups.length === 0 : offer !== 'none' && !(playable && !options.data))
  const cancels = groups.filter((g) => g.cancel.length > 0)
  const opens = canOpen && !!openId
  // A click for a new tab or window leaves this page as it is.
  const opened = (e: MouseEvent) => { if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) onOpen() }

  const seasons = details.data?.seasons ?? []
  const length = series ? seasonsText(seasons) : formatRuntime(t?.runtime_s)
  const year = t?.year ?? hit.year
  const genres = t?.genres.slice(0, 4).join(', ')
  const line = [t?.content_rating, length ?? (series ? 'Series' : 'Movie'), genres].filter(Boolean)
  const rating = details.data?.rating
  const trailers = details.data?.trailers ?? []
  const facts = t ? titleFacts(t) : []
  const crew = keyCrew(details.data?.crew)
  const what = series ? 'series' : 'movie'
  // With a crew but no cast there is nothing to show in the cast's place. With neither, a note says so.
  const people = details.data && (details.data.cast.length > 0 || details.data.crew.length === 0)

  const imdb = details.data?.external_ids.imdb
  const tmdb = details.data?.external_ids.tmdb ?? (t?.provider === 'tmdb' ? t.provider_id : undefined)
  const links = [
    ...(imdb ? [{ label: 'IMDb', href: `https://www.imdb.com/title/${encodeURIComponent(imdb)}/` }] : []),
    ...(tmdb ? [{ label: 'TMDB', href: `https://www.themoviedb.org/${series ? 'tv' : 'movie'}/${encodeURIComponent(tmdb)}` }] : []),
  ]

  return (
    // A title's own information (Get Info, or a click on its clear art) fades in, and out before it closes.
    <Drawer variant={phone ? 'bottom' : 'modal'} head="float" title={name} onClose={onClose} fade={libraryItem && !phone} className="td-details-panel rqc-panel">
      <div className="rqc" style={tint ? { '--rqc-tint': tint } as CSSProperties : undefined}>
        {/* The backdrop behind the top of the card, fading into it. Until it comes (or when the provider has none) the
            poster, blurred; the backdrop fades in over it, so the band never jumps from one picture to the other. */}
        <div className="rqc-art" aria-hidden="true" data-shown={artShown || undefined} data-playing={playing ? '' : undefined}>
          {poster && <div key="ambient" className="rqc-ambient" style={{ backgroundImage: `url("${poster}")` }} />}
          {backdrop && <div key="backdrop" className="rqc-backdrop" style={{ backgroundImage: `url("${backdrop}")` }} />}
        </div>
        {playing ? <TrailerPlayer trailers={trailers} playing={playing} onPlay={setPlaying} onClose={() => setPlaying(null)} /> : (
        <div className="rqc-head" data-drawer-grab={phone || undefined} data-poster={withPoster || undefined}>
          {withPoster && (
            <div className="rqc-poster">
              {poster ? <img src={poster} alt="" /> : <span aria-hidden="true">{name}</span>}
            </div>
          )}
          <div className="rqc-head-txt">
            <h3 className="rqc-title" data-logo={logo ? '' : undefined} aria-label={logo && (year ? `${name} (${year})` : name)}>
              {logo ? <img src={logo} alt="" /> : <>{name}{year ? <>{' '}<span className="rqc-year">({year})</span></> : null}</>}
            </h3>
            {line.length > 0 && (
              <p className="rqc-line">
                {rating && <span className="rqc-rating" title={`${rating.votes.toLocaleString('en-US')} votes`}>★ {rating.value.toFixed(1)}</span>}
                {match && <span className="rqc-match">{match.percent}% match</span>}
                {[logo && year, ...line].filter(Boolean).map((part, i) => <span key={i}>{part}</span>)}
              </p>
            )}
            {match && match.because.length > 0 && <p className="rqc-why">{becauseText(match.because)}</p>}
            {t?.tagline && <p className="rqc-tagline">{t.tagline}</p>}
            {t?.overview && <p className="rqc-overview">{t.overview}</p>}
          </div>
          <div className="rqc-acts-row">
            {(asks || cancels.length > 0 || opens || trailers.length > 0) && (
              <HeroActions className="td-hero-acts rqc-acts">
                {opens && playable && <Link className="btn hero-btn primary" to={`/title/${openId}`} onClick={opened}>Open</Link>}
                {asks && (
                  <>
                    <HeroButton data-checking={hidden || undefined} disabled={hidden || inFlight} onClick={() => setGranular(true)}>
                      {!hidden && offer === 'more' && series ? 'Request More…' : 'Request…'}
                    </HeroButton>
                    {(hidden || offer === 'new') && (
                      <HeroButton primary data-checking={hidden || undefined} disabled={hidden || inFlight} onClick={() => quick.mutate({ metadata_id: metadataId ?? '' })}>
                        {quick.isPending ? 'Requesting…' : 'Quick Request'}
                      </HeroButton>
                    )}
                  </>
                )}
                {cancels.map((g) => (
                  <HeroButton key={g.key} disabled={cancel.isPending} onClick={() => cancel.mutate(g.cancel)}>
                    {cancel.isPending && cancel.variables === g.cancel ? 'Canceling…' : g.seasons ? `Cancel Request for ${g.seasons}` : 'Cancel Request'}
                  </HeroButton>
                ))}
                {/* A title with no file can still be opened on purpose, to monitor it or to search it. */}
                {opens && !playable && <Link className="btn hero-btn" to={`/title/${openId}`} onClick={opened}>Open</Link>}
                {trailers.length > 0 && <HeroButton onClick={() => setPlaying(trailers[0]!)}><PlayIcon filled />Watch Trailer</HeroButton>}
              </HeroActions>
            )}
            {/* "Already requested" is said by the state line, which the refusal reads again. */}
            {quick.isError && !isRequestExists(quick.error) && <p className="tdf-error rqc-error" role="alert">{requestRefusal(quick.error)}</p>}
            {cancel.isError && <p className="tdf-error rqc-error" role="alert">{requestRefusal(cancel.error)}</p>}
            <p className="rqc-state" data-state={state} role="status">
              {lines.filter((line): line is string => !!line).map((line, i) => <Fragment key={line}>{i > 0 && ' '}<span>{line}</span></Fragment>)}
            </p>
            {!playable && <LibraryNamesake hit={hit} onOpen={opened} />}
          </div>
        </div>
        )}
        {/* One order for every width: the cast, the key crew, the seasons, the facts, the whole crew. A wide
            panel puts the facts beside the first three; the crew is under both. */}
        <div className="rqc-body">
          <div className="rqc-main">
            {details.isError && <p className="ef-none rqc-error" role="alert">More details could not be loaded.</p>}
            {!detailsSettled ? <CastSkeleton what={what} /> : people && (
              <EpisodeFacts credits={details.data} what={what} pending={false} links={[]} makers={false} crew={false} />
            )}
            {crew.length > 0 && (
              <dl className="rqc-crew" aria-label="Key Crew">
                {crew.map(([job, names]) => <div key={job}><dt>{job}</dt><dd>{names}</dd></div>)}
              </dl>
            )}
            {seasons.length > 0 && <Seasons seasons={seasons} seriesId={openId} held={heldSeasons} />}
          </div>
          {(facts.length > 0 || links.length > 0) && (
            <div className="rqc-side">
              <div className="rqc-facts" data-material="well">
                {facts.length > 0 && <dl>{facts.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>}
                {links.length > 0 && (
                  <p className="rqc-links">{links.map((l) => <a key={l.label} href={l.href} target="_blank" rel="noreferrer">{l.label} <span aria-hidden="true">↗</span></a>)}</p>
                )}
              </div>
            </div>
          )}
          <CrewFolds credits={details.data} />
        </div>
      </div>
    </Drawer>
  )
}
