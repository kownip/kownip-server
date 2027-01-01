import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Link, useNavigate } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { BackIcon, DisclosureChevronIcon, DotsIcon, Hero, HeroTitle, Menu, PosterArt, SkeletonBar, getConfig, imageWidthFor, posterSrc, useErrorToast, useTapPress, useToast, type MenuEntry } from '@kow/shared'
import { cardCssWidth, useWindowCardScale } from '../../cardSize'
import { BadgeNames, PosterBadges } from '../../badges/PosterBadges'
import { heroSrc, logoSrc } from '../titleImages'
import { TopBar } from '../../home/page/TopBar'
import { ChromeProvider } from '../../home/chrome'
import { tokensChrome } from '../../home/TokensChrome'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { TITLE_ART, arrivedByCard, closeTitle, titlePeek } from '../transition'
import { useInTitleSheet, useTitleFrame, useTitlePhone } from '../titleFrame'
import { loadSeriesProgress } from '../../queries/titleCalls'
import { moreTitlesQuery } from '../../queries/titles'
import { useBackdropScroll } from '../../phone/backdropScroll'
import { type Movie, type Series, airDate, art, hue, language, minutes, seasonsText } from './model'
import { useListedSeasons } from './hooks'

/** What moss knows about the film, as a quiet two-column list. Rows with nothing to say are left out. */
export function MovieDetails({ movie }: { movie: Movie }) {
  const rows: [string, string][] = ([
    ['Released', airDate(movie.release_date)],
    ['Original title', movie.original_title && movie.original_title !== movie.title ? movie.original_title : ''],
    ['Language', movie.original_language ? language(movie.original_language) : ''],
    ['Spoken', movie.spoken_languages.map(language).join(', ')],
    ['Studios', movie.production_companies.join(', ')],
    ['Countries', movie.production_countries.join(', ')],
    ['Collection', movie.collection_name],
    ['Keywords', movie.keywords.slice(0, 8).join(', ')],
  ] as [string, string][]).filter(([, v]) => v)
  if (!rows.length) return null
  return (
    <section className="td-sec" aria-label="Details">
      <h2>Details</h2>
      <dl className="td-det">{rows.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>
    </section>
  )
}

/** A row of the other titles in the movie's library, with Home's cards. */
export function MoreTitles({ libraryId, selfId, library }: { libraryId: string; selfId: string; library?: string }) {
  const navigate = useNavigate()
  const start = useRoomPlay()
  const toast = useToast()
  const showError = useErrorToast()
  const more = useQuery(moreTitlesQuery(libraryId))
  const width = cardCssWidth('medium', false, useTitlePhone(), useWindowCardScale())
  const items = (more.data ?? []).filter((t) => t.id !== selfId).slice(0, 20)
  if (!items.length) return null
  return (
    <section className="td-sec" aria-label="More from the library">
      <h2>{library ? `More from ${library}` : 'More from this library'}</h2>
      <div className="hm-row">
        {items.map((t) => (
          <div key={t.id} className="hm-card">
            <button type="button" className="hm-open" onKeyDown={(e) => {
              if (e.key !== 'Enter') return
              e.preventDefault()
              void (async () => {
                try {
                  const id = t.kind === 'movie' ? t.id : (await loadSeriesProgress(t.id)).next_episode_id
                  if (id) start({ id, title: t.title })
                  else toast('Nothing to play in this series yet.')
                } catch (err) { showError(err, "Couldn't start this") }
              })()
            }} onClick={() => navigate(`/title/${t.id}`)}>
              <PosterArt className="hm-art" style={t.poster ? { background: `url("${posterSrc(t.poster, getConfig().apiBase, imageWidthFor(width))}") center / cover` } : undefined}>{!t.poster && <b>{t.title}</b>}<PosterBadges facts={t.badges} /></PosterArt>
              <span className="hm-cap"><span className="hm-t">{t.title}</span><span className="hm-d">{t.year || ''}</span></span>
              <BadgeNames facts={t.badges} />
            </button>
          </div>
        ))}
      </div>
    </section>
  )
}

/* ---- the page ---- */

function CompactTitleHeader({ children, action, trailing }: { children: ReactNode; action?: ReactNode; trailing?: ReactNode }) {
  const navigate = useNavigate()
  return (
    <header className="td-hero-summary">
      <div className="td-hero-summary-heading">
        <button type="button" className="td-back td-back-icon quiet" data-material="control" aria-label="Back" onClick={() => closeTitle(navigate)}><BackIcon /></button>
        <div className="td-hero-summary-copy">{children}</div>
      </div>
      {action}
      {trailing}
    </header>
  )
}

/** The library's name, linking to its page when known; plain text otherwise. */
function LibraryLink({ info, library, fallback }: { info: Movie | Series; library?: string; fallback?: string }) {
  if (library) return <Link className="td-crumb-link" to={`/library/${encodeURIComponent(info.library_id)}`}>{library}</Link>
  return <>{library ?? fallback}</>
}

export function TitleHero({ info, kind, library, collapsed, onToggle, more, onInfo, viewSwitch, children }: {
  info: Movie | Series; kind: 'movie' | 'series'; library?: string
  /** Opens the title's information: the clearart (or the name) is its button. */
  onInfo?: () => void
  collapsed: boolean; onToggle: (animate: boolean) => void; children: (toggle: ReactNode) => ReactNode
  /** The More menu's entries, for the collapsed header's More button (the expanded hero has its own, in `children`). */
  more: MenuEntry[]
  /** The episode view switch: the collapsed header holds it beside More (the open hero's list header has it). */
  viewSwitch?: ReactNode
}) {
  const navigate = useNavigate()
  const backdrop = heroSrc(info.backdrop_url ?? info.poster_url)
  const logo = logoSrc(info.logo_url)
  const rating = ratingText(info)
  const [open, setOpen] = useState(false)
  const disclosure = useRef<HTMLButtonElement>(null)
  const [changedLayout, setChangedLayout] = useState(false)
  const restoreDisclosureFocus = useRef<boolean | undefined>(undefined)
  useLayoutEffect(() => {
    if (restoreDisclosureFocus.current === undefined) return
    if (window.scrollY) window.scrollTo({ top: 0, behavior: 'instant' })
    if (restoreDisclosureFocus.current) disclosure.current?.focus({ preventScroll: true })
    restoreDisclosureFocus.current = undefined
  }, [collapsed])
  // The synopsis is clamped (3 lines, 2 on a phone): the toggle and the hero's keyboard stop exist only while it is cut off.
  const lede = useRef<HTMLParagraphElement>(null)
  const [cut, setCut] = useState(false)
  useLayoutEffect(() => {
    const el = lede.current
    if (!el) return
    const hero = el.closest<HTMLElement>('.hero')
    const measure = () => {
      el.style.setProperty('--lede-full-height', `${el.scrollHeight}px`)
      const style = getComputedStyle(el)
      const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.getPropertyValue('--lh-base'))
      const collapsedHeight = lineHeight * parseFloat(style.getPropertyValue('--lede-lines'))
      hero?.style.setProperty('--lede-extra-height', `${Math.max(0, el.clientHeight - (collapsedHeight || el.clientHeight))}px`)
      setCut(el.scrollHeight > (collapsedHeight || el.clientHeight) + 1)
    }
    measure()
    const watch = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(measure)
    watch?.observe(el)
    return () => { watch?.disconnect(); hero?.style.removeProperty('--lede-extra-height') }
  }, [info.overview, collapsed])
  const seasons = seasonsText(useListedSeasons(kind === 'series' ? (info as Series) : undefined))
  const toggleLabel = collapsed ? 'Expand hero' : 'Collapse hero'
  const toggle = kind === 'series' && (
    <button ref={disclosure} type="button" className="td-hero-toggle" data-hero-ink={!collapsed || undefined}
      aria-expanded={!collapsed} aria-label={toggleLabel} title={toggleLabel} onClick={(event) => {
        restoreDisclosureFocus.current = document.activeElement === disclosure.current
        setChangedLayout(true)
        onToggle(event.detail > 0)
      }}>
      <span className="td-hero-toggle-glass" data-material="control" aria-hidden="true" />
      <DisclosureChevronIcon />
    </button>
  )
  if (collapsed) return (
    <CompactTitleHeader action={toggle} trailing={more.length > 0 || viewSwitch ? <div className="td-hero-summary-more">{viewSwitch}{more.length > 0 && <Menu label="More actions" items={more} triggerClassName="btn td-hero-summary-more-btn" triggerMaterial="control" triggerLabel="More actions"><DotsIcon /></Menu>}</div> : undefined}>
      <HeroTitle key={logo ?? info.title} title={info.title} src={logo} onOpen={onInfo} />
      <p className="td-facts">{library ? <span><LibraryLink info={info} library={library} /></span> : null}{info.year ? <span>{info.year}</span> : null}{seasons ? <span>{seasons}</span> : null}</p>
    </CompactTitleHeader>
  )
  const facts: Array<[ReactNode, string?]> = [
    [info.year || undefined],
    [info.content_rating && <span className="td-rated">{info.content_rating}</span>],
    [rating],
    [kind === 'series' ? seasons : minutes((info as Movie).runtime_s)],
    [info.status || undefined, 'td-status'],
    [info.genres.join(', ') || undefined, 'td-genre'],
  ]
  const shown = facts.filter(([f]) => f)
  return (
    <Hero
      label={info.title} art={backdrop ? `url("${backdrop}")` : 'var(--ground)'} hue={hue(info.id)} transitionName={arrivedByCard() ? TITLE_ART : undefined} still={arrivedByCard() || changedLayout}
      stop={cut || open ? { label: 'Summary', expanded: open, onToggle: () => setOpen((o) => !o) } : undefined}
      top={<>
        <button type="button" className="td-back quiet" data-material="control" onClick={() => closeTitle(navigate)}><BackIcon />Back</button>
        <span className="td-crumb"><LibraryLink info={info} library={library} fallback={kind === 'series' ? 'Series' : 'Movies'} /> › {info.title}</span>
      </>}
    >
      <HeroTitle key={logo} title={info.title} src={logo} onOpen={onInfo} />
      {info.tagline && <p className="hero-eyebrow td-tagline">“{info.tagline}”</p>}
      <p className="hero-meta td-facts">
        {shown.map(([f, cls], i) => <span key={i} className={cls}>{f}</span>)}
      </p>
      {info.overview && (
        <div className="td-lede" data-open={open || undefined}>
          <p ref={lede} className="hero-lede">{info.overview}</p>
          {(cut || open) && <button type="button" className="td-lede-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Less' : 'More'}</button>}
        </div>
      )}
      {children(toggle)}
    </Hero>
  )
}

/** The score as a fact. 0 is a title that nobody has rated yet. */
const ratingText = ({ ratings }: Movie | Series) => { const value = ratings[0]?.value; return value && value <= 10 ? `★ ${value.toFixed(1)}` : undefined }

/** The phone's title header, in place of the hero (as the Plex phone app): the backdrop across the top, blending into
    the ground, with the clear art (or the title) centred near its foot; then, centred, the facts, the genres and the
    actions; then the overview cut to three lines (a tap opens the rest). The backdrop lags and dims as the page scrolls,
    as Home's hero does (useBackdropScroll). There is no poster. */
export function PhoneTitleHeader({ info, kind, onInfo, children }: { info: Movie | Series; kind: 'movie' | 'series'; onInfo?: () => void; children: ReactNode }) {
  const backdrop = heroSrc(info.backdrop_url ?? info.poster_url)
  const logo = logoSrc(info.logo_url)
  const rating = ratingText(info)
  const [open, setOpen] = useState(false)
  const [logoFailed, setLogoFailed] = useState(false)
  const top = useRef<HTMLDivElement>(null)
  const name = useRef<HTMLButtonElement>(null)
  useTapPress(name)
  const inSheet = useInTitleSheet()
  useBackdropScroll(top, true)
  const face = logo && !logoFailed ? <img src={logo} alt={info.title} onError={() => setLogoFailed(true)} /> : <span className="hero-title-text">{info.title}</span>
  const peekPoster = titlePeek(info.id)?.poster
  const backdropReady = useDecoded(peekPoster ? backdrop : undefined)
  const [peekDone, setPeekDone] = useState(false)
  const seasons = seasonsText(useListedSeasons(kind === 'series' ? (info as Series) : undefined))
  const facts = [
    info.year ? String(info.year) : undefined,
    info.content_rating || undefined,
    kind === 'series' ? seasons : minutes((info as Movie).runtime_s) || undefined,
    rating,
  ].filter(Boolean)
  return (
    <header className="td-ph" aria-label={info.title}>
      {/* In the sheet: the colour wash, the same backdrop heavily blurred and dimmed, fixed to the sheet behind the
          content. The sharp picture fades into it. */}
      {inSheet && <div className="td-wash" aria-hidden="true"><div className="td-wash-img" style={{ background: art(info.id, backdrop) }} /></div>}
      {/* A card opened on a phone grows into this picture (the shared name, title/transition.ts). */}
      <div ref={top} className="td-ph-top" style={{ viewTransitionName: arrivedByCard() ? TITLE_ART : undefined }}>
        {/* The frame stays put and carries the sheet's bottom fade; the picture inside it moves with the scroll. */}
        <div className="td-ph-art" aria-hidden="true">
          <div className="td-ph-back" style={{ background: art(info.id, backdrop) }} />
          {/* The skeleton's soft card poster stays on top until the backdrop has loaded, then fades into it. */}
          {peekPoster && !peekDone && <PeekPoster src={peekPoster} gone={backdropReady} onGone={() => setPeekDone(true)} />}
        </div>
        <div className="td-ph-shade" aria-hidden="true" />
        <h1 className="td-ph-title">
          {onInfo ? <button ref={name} type="button" className="hero-title-btn" aria-haspopup="dialog" title="Title information" onClick={onInfo}>{face}</button> : face}
        </h1>
      </div>
      <div className="td-ph-body">
        {facts.length > 0 && <p className="td-ph-facts">{facts.join(' · ')}</p>}
        {info.genres.length > 0 && <p className="td-ph-genres">{info.genres.join(', ')}</p>}
        <div className="td-ph-acts">{children}</div>
        {info.overview && (
          <button type="button" className="td-ph-lede" data-open={open || undefined} aria-expanded={open} onClick={() => setOpen(!open)}>
            <span>{info.overview}</span>
          </button>
        )}
      </div>
    </header>
  )
}

/** True once picture `src` is loaded and decoded (or failed: nothing better will come); false without `src`. */
function useDecoded(src: string | undefined) {
  const [done, setDone] = useState<string>()
  useEffect(() => {
    if (!src) return
    let live = true
    const img = new Image()
    img.src = src
    void img.decode().catch(() => undefined).then(() => { if (live) setDone(src) })
    return () => { live = false }
  }, [src])
  return !!src && done === src
}

/** The opening card's poster, soft and dimmed, in the phone header's picture area while the real backdrop is not
    there yet. With `gone` it fades out, then calls `onGone`. */
function PeekPoster({ src, gone = false, onGone }: { src: string; gone?: boolean; onGone?: () => void }) {
  return (
    <div className="td-ph-peek" data-gone={gone || undefined} onTransitionEnd={(e) => { if (gone && e.target === e.currentTarget) onGone?.() }}>
      <div className="td-ph-back" style={{ backgroundImage: `url("${src}")` }} />
    </div>
  )
}

/** PhoneTitleHeader's shape while the title loads, from the same classes, so the picture, the title, the facts, the
    Play row, the icon row and the overview fill in where they stand. A title opened from a card (`titlePeek`) shows
    what the card showed: its poster, soft, in the picture area, and its name and year. Bars stand for the rest. */
function PhoneTitleSkeleton({ id }: { id: string }) {
  const seen = titlePeek(id)
  return (
    <header className="td-ph" aria-label={seen ? `Loading ${seen.title}` : 'Loading title'}>
      <div className="td-ph-top" style={{ viewTransitionName: arrivedByCard() ? TITLE_ART : undefined }}>
        <div className="td-ph-art" aria-hidden="true">{seen?.poster && <PeekPoster src={seen.poster} />}</div>
        <div className="td-ph-shade" aria-hidden="true" />
        <div className="td-ph-title">{seen ? seen.title : <SkeletonBar width="min(220px, 55vw)" className="td-sk-ph-title" />}</div>
      </div>
      <div className="td-ph-body" aria-hidden="true">
        <p className="td-ph-facts">{seen?.year ? <>{seen.year} · <SkeletonBar width={100} /></> : <SkeletonBar width={150} />}</p>
        <p className="td-ph-genres"><SkeletonBar width={110} className="td-sk-ph-small" /></p>
        <div className="td-ph-acts">
          <div className="la-play"><SkeletonBar className="td-sk-ph-play" /></div>
          <div className="la-row">
            {[0, 1, 2].map((i) => (
              <span key={i} className="la-act"><SkeletonBar className="td-sk-ph-disc" /><SkeletonBar width={44} className="td-sk-ph-small" /></span>
            ))}
          </div>
        </div>
        <div className="td-sk-ph-lede"><SkeletonBar width="100%" /><SkeletonBar width="100%" /><SkeletonBar width="70%" /></div>
      </div>
    </header>
  )
}

/** The page while its title is still loading: the real page's top bar and hero frame with bars where the words will be,
    so opening a title fills in rather than flashing a different page first. */
export function TitleLoading({ id = '', collapsed }: { id?: string; collapsed: boolean }) {
  const navigate = useNavigate()
  const phone = useTitlePhone()
  const inSheet = useInTitleSheet()
  const frame = useTitleFrame()
  const peekPoster = titlePeek(id)?.poster
  if (phone) return (
    <ChromeProvider value={tokensChrome}>
      <div className={`hm td td--phone${frame}`} data-skin="tokens" aria-busy="true">
        {!inSheet && <TopBar onBack={() => closeTitle(navigate)} />}
        {/* In the sheet: the wash layer the loaded page puts its blurred backdrop in, here the card's poster (or the
            plain ground). */}
        {inSheet && <div className="td-wash" aria-hidden="true"><div className="td-wash-img" style={{ background: peekPoster ? `url("${peekPoster}")` : 'var(--ground)' }} /></div>}
        <main><PhoneTitleSkeleton id={id} /></main>
      </div>
    </ChromeProvider>
  )
  return (
    <ChromeProvider value={tokensChrome}>
      <div className="hm td" data-skin="tokens" data-hero-collapsed={collapsed || undefined} aria-busy="true">
        <TopBar onBack={() => closeTitle(navigate)} />
        <main>
          {collapsed ? <CompactTitleHeader>
            <h1 aria-label="Loading title"><SkeletonBar width="min(220px, 45vw)" /></h1>
            <p className="td-facts"><SkeletonBar width={112} /></p>
          </CompactTitleHeader> : <Hero
            label="Loading title" art="var(--ground)" hue={0} transitionName={arrivedByCard() ? TITLE_ART : undefined} still={arrivedByCard()}
            top={<button type="button" className="td-back quiet" data-material="control" onClick={() => closeTitle(navigate)}><BackIcon />Back</button>}
          >
            <h1><SkeletonBar width="min(420px, 60%)" className="td-sk-title" /></h1>
            <p className="hero-meta td-facts"><SkeletonBar width={200} /></p>
          </Hero>}
        </main>
      </div>
    </ChromeProvider>
  )
}
