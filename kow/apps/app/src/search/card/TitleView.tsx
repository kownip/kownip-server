// One title in the window: the hero over its scenes, and the shelves under it.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { getConfig, imageWidthFor, posterSrc, usePhoneLayout, type SearchHit } from '@kow/shared'
import { logoSrc } from '../../title/titleImages'
import { TrailerCards, TrailerPlayer, type Trailer } from '../Trailer'
import { Actions } from './Actions'
import { ReelBars, ReelScenes } from './Reel'
import { EpisodeShelf, EpisodesWait, PeopleShelf, PeopleWait, Shelf, SimilarShelf, SimilarWait } from './Shelves'
import { lengthText, titleFacts, titleLinks } from './facts'
import { useLoaded } from './useLoaded'
import { useReel, useSeen } from './useReel'
import { useTitle, type Shown } from './useTitle'
import './TitleView.css'

/** The poster's widest drawn width (px). */
const POSTER_W = 168
/** The card of a trailer (px). */
const TRAILER_W = 216
const MAX_GENRES = 2
/** A name with more letters than this is drawn smaller. */
const LONG_NAME = 32
const MAX_STARS = 3

/** A lower match is not shown as a number: it says why the title is here, and "55% match" would speak against it. */
const LEAST_MATCH = 70

/** "91% match  Because you watched Monster and Sherlock". */
function MatchLine({ match }: { match: NonNullable<Shown['match']> }) {
  const names = new Intl.ListFormat('en', { type: 'conjunction' }).formatToParts(match.because)
  return (
    <p className="rqc-match">
      {match.percent >= LEAST_MATCH && <><b>{match.percent}% match</b>{' '}</>}
      {names.length > 0 && <span>Because you watched {names.map((part, i) => (part.type === 'element' ? <strong key={i}>{part.value}</strong> : part.value))}</span>}
    </p>
  )
}

/** Two lines of what it is about, with More when there is more. */
function Overview({ text }: { text: string }) {
  const box = useRef<HTMLParagraphElement>(null)
  const [open, setOpen] = useState(false)
  const [cut, setCut] = useState(false)
  useLayoutEffect(() => {
    const el = box.current
    if (!el || open) return
    const measure = () => setCut(el.scrollHeight > el.clientHeight + 1)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [open, text])
  return (
    <div className="rqc-overview" data-cut={(cut && !open) || undefined}>
      <p ref={box} data-open={open || undefined}>{text}</p>
      {(cut || open) && <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Less' : 'More'}</button>}
    </div>
  )
}

/** The names that are in one sentence under "Starring". */
function Starring({ names }: { names: string[] }) {
  return <p className="rqc-stars">Starring {names.map((name, i) => <span key={name}>{i > 0 && ', '}<b>{name}</b></span>)}</p>
}

export function TitleView({ shown, hidden, onSimilar, onGranular, onOpen }: {
  shown: Shown
  /** Another title is in the window. This one keeps its state for the way back. */
  hidden: boolean
  onSimilar: (hit: SearchHit) => void
  onGranular: (id: string, name: string) => void
  onOpen: () => void
}) {
  const phone = usePhoneLayout()
  const title = useTitle(shown)
  const { hit, match } = shown
  const { id, row, details, series, settled, seasons } = title
  const hero = useRef<HTMLDivElement>(null)
  const seen = useSeen(hero)
  const reel = useReel(details?.scenes ?? (details?.backdrop_url ? [details.backdrop_url] : []))
  const [playing, setPlaying] = useState<Trailer | null>(null)
  const trailerButton = useRef<HTMLDivElement>(null)
  const closed = useRef(false)
  useEffect(() => {
    if (playing || !closed.current) return
    closed.current = false
    trailerButton.current?.querySelector('button')?.focus()
  }, [playing])

  // The poster that was clicked stays: the provider's (in the details) is often another picture, and a swap reads as a flicker.
  const poster = useLoaded(posterSrc(hit.poster_url ?? row?.poster_url, getConfig().apiBase, imageWidthFor(POSTER_W))).src
  const logo = useLoaded(logoSrc(details?.logo_url))
  // The name, the logo and the first scene come together, or after a moment without what is still missing: each of them on
  // its own arrival would change the hero two or three times.
  const ready = title.waited || (settled && logo.done && (!!reel.shown || reel.scenes.length === 0))
  // With a scene the poster would show the title twice. Its place is not drawn before that is known.
  const plain = settled && reel.scenes.length === 0
  const paused = !seen || hidden || !!playing

  const trailers = details?.trailers ?? []
  const stars = (details?.cast ?? []).slice(0, MAX_STARS).map((c) => c.name)
  const line = [...(row?.genres.slice(0, MAX_GENRES) ?? []), lengthText(series, row, seasons) ?? (series ? 'Series' : 'Movie'), title.year].filter(Boolean)
  const facts = row ? titleFacts(row, details) : []
  const links = titleLinks(row, details)
  const rating = details?.rating

  return (
    <div className="rqc" hidden={hidden}>
      {playing && <TrailerPlayer trailers={trailers} playing={playing} onPlay={setPlaying} onClose={() => { closed.current = true; setPlaying(null) }} />}
      <div ref={hero} className="rqc-hero" hidden={!!playing} data-drawer-grab={phone || undefined} data-plain={plain || undefined} data-ready={ready || undefined}>
        {/* The poster, blurred, until the first scene is there, and where there is none. */}
        {poster && <div className="rqc-ambient" aria-hidden="true" style={{ backgroundImage: `url("${poster}")` }} />}
        <ReelScenes reel={reel} paused={paused} />
        <div className="rqc-shade" aria-hidden="true" />
        {plain && <div className="rqc-poster">{poster ? <img src={poster} alt="" /> : <span aria-hidden="true">{title.name}</span>}</div>}
        <div className="rqc-text">
          <h2 tabIndex={-1} data-long={title.name.length > LONG_NAME || undefined} aria-label={title.name}>{logo.src ? <img src={logo.src} alt="" /> : title.name}</h2>
          <p className="rqc-line">
            {rating && <span className="rqc-rating" title={`${rating.votes.toLocaleString('en-US')} votes`}>★ {rating.value.toFixed(1)}</span>}
            {line.map((part, i) => <span key={i}>{part}</span>)}
            {row?.content_rating && <span className="rqc-rated">{row.content_rating}</span>}
          </p>
          {match && <MatchLine match={match} />}
          {row?.overview && <Overview text={row.overview} />}
          <Actions title={title} hit={hit} trailerRef={trailerButton} onGranular={() => id && onGranular(id, title.name)} onTrailer={trailers[0] && (() => setPlaying(trailers[0]!))} onOpen={onOpen} />
        </div>
        <div className="rqc-side">
          {stars.length > 0 && <Starring names={stars} />}
          <ReelBars reel={reel} paused={paused} />
        </div>
      </div>
      <div className="rqc-shelves">
        {title.detailsFailed && <p className="rqc-failed" role="alert">More details could not be loaded.</p>}
        {!settled && series && <EpisodesWait />}
        {id && seasons.length > 0 && <EpisodeShelf id={id} seasons={seasons} heldOf={title.heldOf} />}
        {trailers.length > 1 && !playing && (
          // A scene, not YouTube's still: YouTube hears nothing before a trailer plays.
          <Shelf name="Trailers"><TrailerCards trailers={trailers} picture={(_, i) => posterSrc(reel.scenes[(i + 1) % reel.scenes.length], getConfig().apiBase, imageWidthFor(TRAILER_W))} onPlay={setPlaying} /></Shelf>
        )}
        {!settled && <SimilarWait />}
        {id && details && <SimilarShelf id={id} onOpen={(similar) => { setPlaying(null); onSimilar(similar) }} />}
        {!settled && <PeopleWait />}
        {details && <PeopleShelf details={details} />}
        {(facts.length > 0 || links.length > 0) && (
          <dl className="rqc-facts">
            {facts.map(([name, value]) => <div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}
            {links.length > 0 && <div><dt>More</dt><dd>{links.map((l) => <a key={l.label} href={l.href} target="_blank" rel="noreferrer">{l.label} <span aria-hidden="true">↗</span></a>)}</dd></div>}
          </dl>
        )}
      </div>
    </div>
  )
}
