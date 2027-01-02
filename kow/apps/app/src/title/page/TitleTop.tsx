// The top of a title's page: its pictures from edge to edge, one after another, with its name low at the left, what it is about, and the
// buttons. The same at every width; TitleTop.css places the parts.
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { getConfig, imageWidthFor, posterSrc, SkeletonBar } from '@kow/shared'
import { useListedSeasons } from '../detail/hooks'
import { seasonsText } from '../detail/model'
import { heroSrc, logoSrc } from '../titleImages'
import { TITLE_ART, arrivedByCard, titlePeek } from '../transition'
import { ReelBars, ReelScenes } from './Reel'
import { formatRuntime, lengthText } from './facts'
import { useLoaded } from './useLoaded'
import { useReel, useReelSwipe, useSeen } from './useReel'
import type { TitleModel } from './useTitle'
import './TitleTop.css'

/** The poster's widest drawn width (px). */
const POSTER_W = 220
const MAX_GENRES = 2
/** A name with more letters than this is drawn smaller. */
const LONG_NAME = 32
const MAX_STARS = 3

/** A lower match is not shown as a number: it says why the title is here, and "55% match" would speak against it. */
const LEAST_MATCH = 70

/** "91% match  Because you watched Monster and Sherlock". */
function MatchLine({ match }: { match: NonNullable<TitleModel['match']> }) {
  const names = new Intl.ListFormat('en', { type: 'conjunction' }).formatToParts(match.because)
  return (
    <p className="tt-match">
      {match.percent >= LEAST_MATCH && <><b>{match.percent}% match</b>{' '}</>}
      {names.length > 0 && <span>Because you watched {names.map((part, i) => (part.type === 'element' ? <strong key={i}>{part.value}</strong> : part.value))}</span>}
    </p>
  )
}

/** What a title or an episode is about, cut to a few lines (`--story-lines`), with More when there is more. */
export function Story({ text, className = '' }: { text: string; className?: string }) {
  const box = useRef<HTMLParagraphElement>(null)
  const [open, setOpen] = useState(false)
  const [cut, setCut] = useState(false)
  const [of, setOf] = useState(text)
  if (of !== text) { setOf(text); setOpen(false) }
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
    <div className={`tt-story ${className}`.trim()} data-cut={(cut && !open) || undefined}>
      <p ref={box} data-open={open || undefined}>{text}</p>
      {(cut || open) && <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Less' : 'More'}</button>}
    </div>
  )
}

/** The names that are in one sentence under "Starring". */
function Starring({ names }: { names: string[] }) {
  return <p className="tt-stars">Starring {names.map((name, i) => <span key={name}>{i > 0 && ', '}<b>{name}</b></span>)}</p>
}

export function TitleTop({ title, hidden, top, children }: {
  title: TitleModel
  /** A trailer has the place. */
  hidden: boolean
  /** What stands over the pictures at the top left. */
  top?: ReactNode
  /** The buttons, and the lines under them. */
  children: ReactNode
}) {
  const { row, loaded, details, series, pictures } = title
  const hero = useRef<HTMLDivElement>(null)
  const seen = useSeen(hero)
  // A card that grows into the page brings its picture with it.
  const [placed] = useState(arrivedByCard)
  const [grown] = useState(() => (placed ? TITLE_ART : undefined))
  const reel = useReel(pictures, placed)
  useReelSwipe(hero, reel.step, pictures.length > 1)
  const peek = titlePeek(title.libraryId ?? '')?.poster
  const poster = useLoaded(posterSrc(title.poster, getConfig().apiBase, imageWidthFor(POSTER_W))).src
  const ambient = peek ?? poster
  const logo = useLoaded(logoSrc(title.logo))
  const known = !!loaded || !!row
  // The name, the logo and the first picture come together, or after a moment without what is still missing: each of them on
  // its own arrival would change the page two or three times.
  const ready = (placed && known) || title.waited || (logo.done && (title.settled || (!!title.logo && pictures.length > 0)) && (!!reel.shown || reel.scenes.length === 0))
  // With a picture the poster would show the title twice. Its place is not drawn before that is known.
  const plain = title.settled && reel.scenes.length === 0
  const paused = !seen || hidden
  const listed = useListedSeasons(loaded?.kind === 'series' ? loaded.series : undefined)
  const length = (loaded ? (loaded.kind === 'movie' ? formatRuntime(loaded.movie.runtime_s) : seasonsText(listed)) : lengthText(series, row, title.seasons)) ?? (series ? 'Series' : 'Movie')
  const line = [...title.genres.slice(0, MAX_GENRES), length, title.year].filter(Boolean)
  const stars = (details?.cast ?? []).slice(0, MAX_STARS).map((c) => c.name)
  const rating = title.rating
  return (
    <section ref={hero} aria-label={title.name || 'Loading Title'} className="tt-hero" hidden={hidden} data-plain={plain || undefined} data-ready={ready || undefined} data-still={placed || undefined}
      data-sideways={pictures.length > 1 || undefined} style={grown ? { viewTransitionName: grown } : undefined}>
      {/* The poster, blurred, until the first picture is there, and where there is none. */}
      {ambient && <div className="tt-ambient" aria-hidden="true"><i style={{ backgroundImage: `url("${ambient}")` }} /></div>}
      <ReelScenes reel={reel} paused={paused} />
      <div className="tt-shade" aria-hidden="true" />
      {top && <div className="tt-back">{top}</div>}
      {plain && <div className="tt-poster">{poster ? <img src={poster} alt="" /> : <span aria-hidden="true">{title.name}</span>}</div>}
      <div className="tt-copy">
        <h1 tabIndex={-1} data-long={title.name.length > LONG_NAME || undefined} aria-label={title.name || 'Loading Title'}>{logo.src ? <img src={logo.src} alt="" /> : title.name}</h1>
        <div className="tt-bars"><ReelBars reel={reel} paused={paused} /></div>
        <div className="tt-words">
          {known ? (
            <p className="tt-line">
              {rating && <span className="tt-rating" title={'votes' in rating ? `${rating.votes.toLocaleString('en-US')} votes` : undefined}>★ {rating.value.toFixed(1)}</span>}
              {line.map((part, i) => <span key={i}>{part}</span>)}
              {title.rated && <span className="tt-rated">{title.rated}</span>}
            </p>
          ) : <p className="tt-line"><SkeletonBar width="220px" /></p>}
          {title.match && <MatchLine match={title.match} />}
          {title.overview ? <Story text={title.overview} /> : !known && <div className="tt-story"><SkeletonBar width="100%" /><SkeletonBar width="70%" /></div>}
        </div>
        {stars.length > 0 && <Starring names={stars} />}
        <div className="tt-acts">{children}</div>
      </div>
    </section>
  )
}

/** The picture behind a title in a sheet: its first one, blurred, under everything (TitleSheet.css). */
export function TitleWash({ title }: { title: TitleModel }) {
  const picture = heroSrc(title.pictures[0]) ?? titlePeek(title.libraryId ?? '')?.poster ?? posterSrc(title.poster, getConfig().apiBase, 320)
  return <div className="td-wash" aria-hidden="true">{picture && <div className="td-wash-img" style={{ background: `url("${picture}") center / cover` }} />}</div>
}
