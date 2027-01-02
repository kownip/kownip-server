import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from 'react'
import { Link, useNavigate } from 'react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronIcon, DotsIcon, HeroActions, Hero, Menu, MinusIcon, PlayIcon, SkeletonBar, PosterArt, getConfig, isKeyboardInput, imageSrcSet, imageWidthFor, posterSrc, useElapsed, useErrorToast, useToast, scrollBehavior } from '@kow/shared'
import { BadgeNames, PosterBadges } from '../../badges/PosterBadges'
import { useHeroIntent } from '../heroIntent'
import { deferredRowKey, fetchDeferredRow, savedCards, DEFERRED_ROW_KEY, FIRST_ROWS, type DeferredRow } from '../useHomeRows'
import { prioritizeRow, scheduleRow } from '../deferredRows'
import { MAX_ROW, type Title } from '../model'
import { cardCssWidth, useCardSize, useWindowCardScale } from '../../cardSize'
import { TITLE_ART, openTitle, pendingCardShelf, rememberCardFocus, restoreCardFocus, shrinkName, type Origin } from '../../title/transition'
import { prefetchTitle } from '../../title/prefetch'
import { useLoadingId } from '../../player/context'
import { useRoomPlay } from '../../watch-party/roomPlay'
import { usePhoneLayout } from '../../phone/PhoneChrome'
import { continueQuery } from '../../queries/titles'
import { continueEntryOf } from '../../queries/continueWatching'
import { loadSeriesProgress } from '../../queries/titleCalls'
import { useRemoveFromContinue } from '../../title/useRemoveFromContinue'

const sub = (t: Title) => [t.year, t.meta].filter(Boolean).join(' · ')
export const HERO_HOVER_DWELL_MS = 500
export const SAFARI_FOCUS_DWELL_MS = 350

type Preview = ReturnType<typeof useHeroIntent<Title>>

/** What playing a title plays: a movie itself, a continue-watching card the item it is on, any other series the
    episode moss says to watch next (`next_episode_id`). */
export function usePlayTitle() {
  const client = useQueryClient()
  const start = useRoomPlay()
  const loadingId = useLoadingId()
  const toast = useToast()
  const showError = useErrorToast()
  const play = async (t: Title, origin?: Origin, onNavigate?: () => void) => {
    try {
      // A card from the saved copy names the item and the place of the last visit: wait for moss's list and play what it says now.
      const entry = t.saved ? continueEntryOf(await client.fetchQuery({ ...continueQuery(), staleTime: 30_000 }), t) : undefined
      const id = entry?.item_id ?? (t.saved ? undefined : t.playId) ?? (t.kind === 'movie' ? t.id : (await loadSeriesProgress(t.id)).next_episode_id)
      if (!id) return toast('Nothing to play in this series yet.')
      const label = entry ? (entry.kind === 'episode' ? `${entry.season_number ? `S${entry.season_number} ` : ''}E${entry.episode_number}` : '') : t.saved ? undefined : t.resume?.label
      start({ id, title: t.title, sub: label || undefined, startMs: (entry ? entry.position_ms : t.saved ? undefined : t.resume?.at) || undefined, onNavigate: origin ? () => rememberCardFocus(origin) : onNavigate })
    } catch (err) {
      showError(err, "Couldn't start this")
    }
  }
  return { play, loading: (t: Title) => loadingId === (t.playId ?? t.id) }
}

/** `reveal`: open a series' title page at the current episode instead of its top. Only the Continue watching shelf
    sets it, and only for series: a movie has nothing to reveal, so it always opens at the top of its page. On a phone
    the episode's own sheet opens too, over the title's. */
function Card({ t, wide, preview: hoverPreview, reveal, shelf, fade, heroCurrent }: { t: Title; wide?: boolean; preview?: Preview; reveal?: boolean; shelf: string; fade?: boolean; heroCurrent?: boolean }) {
  // A phone has no hover: a tap opens the title at once, with no preview in the hero first.
  const phone = usePhoneLayout()
  const preview = phone ? undefined : hoverPreview
  const navigate = useNavigate()
  const client = useQueryClient()
  const { play: playTitle, loading } = usePlayTitle()
  const revealEpisode = reveal && t.resume && t.kind === 'series' ? t.playId : undefined
  const to = `/title/${t.id}${revealEpisode ? `?episode=${encodeURIComponent(revealEpisode)}` : reveal && t.resume && t.kind === 'series' ? '?resume' : ''}`
  const button = useRef<HTMLButtonElement>(null)
  const pointerPreview = useRef(false)
  const imageRef = useRef<HTMLImageElement>(null)
  const [imageState, setImageState] = useState<{ url: string; status: 'loaded' | 'shown' | 'error' }>()
  useEffect(() => {
    const reset = () => { if (isKeyboardInput()) pointerPreview.current = false }
    document.addEventListener('kow:input-mode', reset)
    return () => document.removeEventListener('kow:input-mode', reset)
  }, [])
  const poster = posterSrc(t.poster, getConfig().apiBase)
  const cardSize = useCardSize()
  const windowScale = useWindowCardScale()
  const cssWidth = cardCssWidth(cardSize, !!wide, phone, windowScale)
  const status = imageState && imageState.url === poster ? imageState.status : undefined
  const blank = !poster || status === 'error'
  // A card that showed its placeholder keeps it under the picture that arrives, so it does not flash to the skeleton.
  const [wasBlank, setWasBlank] = useState(blank)
  if (blank && !wasBlank) setWasBlank(true)
  useLayoutEffect(() => {
    const image = imageRef.current
    // Already in the cache: show it at once, with no entrance.
    if (poster && image?.complete && image.naturalWidth > 0) setImageState({ url: poster, status: 'shown' })
  }, [poster])
  // A phone keeps Home under the title sheet, at its own scroll: only the row moves the card into view.
  const scrollToCard = useEffectEvent((shrink: boolean) => button.current?.scrollIntoView?.(phone ? { block: 'nearest', inline: 'nearest', behavior: 'instant' } : { block: 'center', inline: 'nearest', behavior: shrink ? 'instant' : scrollBehavior() }))
  // Restore the source card when returning from the title or player. On a phone, Back from a title shrinks the title's
  // header into this card: it takes the shared name, and it is scrolled into place at once, before the browser's
  // "after" snapshot.
  useLayoutEffect(() => {
    const shrink = shrinkName(shelf, t.id)
    if (shrink) {
      const art = button.current?.querySelector<HTMLElement>('.hm-art')
      if (art) art.style.viewTransitionName = TITLE_ART
    }
    if (restoreCardFocus(shelf, t.id)) {
      button.current?.focus({ preventScroll: true })
      scrollToCard(shrink)
    }
  }, [shelf, t.id])
  return (
    <div data-card={`${shelf}:${t.id}`} data-hero-current={heroCurrent || undefined} className={`hm-card${wide ? ' hm-card--wide' : ''}${t.offline ? ' is-offline' : ''}`} onPointerEnter={preview && ((e) => { if (!isKeyboardInput()) { pointerPreview.current = true; preview.enter(t, e) } })} onPointerMove={preview && ((e) => { if (!isKeyboardInput() && !pointerPreview.current) { pointerPreview.current = true; preview.enter(t, e) } })} onPointerLeave={() => { pointerPreview.current = false; if (!isKeyboardInput()) preview?.leave() }} onFocus={preview && (() => preview.now(t))} onBlur={preview && ((e) => { if (!e.currentTarget.contains(e.relatedTarget)) preview.blur() })}>
      <button ref={button} type="button" data-press="parent" className="hm-open" onKeyDown={(e) => { if (e.key === 'Enter' && !t.offline && t.playable !== false) { e.preventDefault(); void playTitle(t, { shelf, id: t.id }) } }} onClick={(e) => openTitle(navigate, e.currentTarget, to, { shelf, id: t.id }, prefetchTitle(client, t.id, phone ? revealEpisode : undefined), fade ? 'fade' : 'morph', { id: t.id, title: t.title, year: t.year || undefined, poster: status === 'loaded' || status === 'shown' ? poster : undefined, episode: phone ? revealEpisode : undefined, place: t.resume?.label, resume: t.resume && !t.saved ? { at: t.resume.at, share: t.resume.pos, left: t.resume.left } : undefined })}>
        <PosterArt className="hm-art">
          {/* A loaded picture fades in over the placeholder or the skeleton; then that goes. */}
          {status !== 'shown' && (wasBlank
            ? <span className="hm-ph" aria-hidden="true" style={{ '--title-hue': t.hue } as CSSProperties}><b>{t.title}</b>{t.year ? <small>{t.year}</small> : null}</span>
            : <span className="hm-image-loading sk" aria-hidden="true" />)}
          {!blank && (
            <img key={poster} ref={imageRef} className="hm-image" src={posterSrc(t.poster, getConfig().apiBase, imageWidthFor(cssWidth))} srcSet={imageSrcSet(poster)} sizes={`${cssWidth}px`} alt="" loading={wide || heroCurrent ? 'eager' : 'lazy'} data-ready={status === 'loaded' || status === 'shown' ? status : undefined}
              onLoad={() => setImageState((previous) => previous?.url === poster && previous.status === 'shown' ? previous : { url: poster, status: 'loaded' })}
              onAnimationEnd={() => setImageState((previous) => previous?.url === poster && previous.status === 'loaded' ? { url: poster, status: 'shown' } : previous)}
              onError={() => setImageState({ url: poster, status: 'error' })} />
          )}
          {t.offline && <span className="hm-badge">Offline</span>}
          <PosterBadges facts={t.badges} place="home" />
          {t.resume && t.resume.at > 0 && <i className="hm-bar-progress"><i style={{ width: `${t.resume.pos * 100}%` }} /></i>}
        </PosterArt>
        <span className="hm-cap">
          <span className="hm-t">{t.title}</span>
          <span className="hm-d">{t.resume ? `${t.resume.label ? `${t.resume.label} · ` : ''}${t.resume.left}` : sub(t)}</span>
        </span>
        <BadgeNames facts={t.badges} place="home" />
      </button>
      {/* Over the picture, not inside the open button: only the disc plays; the rest of the card opens the title. */}
      {!t.offline && t.playable !== false && <span className="hm-disc-box"><button type="button" className="hm-disc" data-material="control" aria-label={`Play ${t.title}`} aria-busy={loading(t) || undefined} onClick={() => { if (!loading(t)) void playTitle(t) }}>
          <PlayIcon filled />
          {loading(t) && <svg className="hm-ring" viewBox="0 0 48 48" aria-hidden="true"><circle className="hm-ring-track" cx="24" cy="24" r="23" pathLength="100" /><circle className="hm-ring-arc" cx="24" cy="24" r="23" pathLength="100" /></svg>}
        </button></span>}
      {reveal && t.playId && <ContinueMore itemId={t.playId} title={t.title} />}
    </div>
  )
}

/** The ⋯ menu of a Continue watching card, in the bottom right corner of the picture. A touch screen has no hover: there the title's
    own More menu has the action. */
function ContinueMore({ itemId, title }: { itemId: string; title: string }) {
  const remove = useRemoveFromContinue()
  return (
    <span className="hm-more-box">
      <Menu label={`${title} actions`} triggerLabel={`More Actions for ${title}`} triggerClassName="hm-more" triggerMaterial="control" items={[
        { label: 'Remove From Continue Watching', icon: <MinusIcon />, onSelect: () => remove({ itemId, title }) },
      ]}>
        <DotsIcon />
      </Menu>
    </span>
  )
}

function BrowseAll({ name, to }: { name: string; to: string }) {
  return (
    <Link to={to} className="hm-card hm-card--all" aria-label={`Browse all from ${name}`}>
      <PosterArt className="hm-art">
        <ChevronIcon />
        <span>Browse All</span>
      </PosterArt>
    </Link>
  )
}

export function Shelf({ name, items, all, wide, preview, reveal, fade, heroTitle }: { name: string; items: Title[]; all?: string; wide?: boolean; preview?: Preview; reveal?: boolean; fade?: boolean; heroTitle?: Title }) {
  return (
    <section className="hm-shelf">
      <h2>{name}</h2>
      <div className="hm-row" data-hero-row={heroTitle && items.slice(0, MAX_ROW).some((t) => t.id === heroTitle.id && t.kind === heroTitle.kind) || undefined}>
        {items.slice(0, MAX_ROW).map((t) => <Card key={t.id} t={t} wide={wide} preview={preview} reveal={reveal} shelf={name} fade={fade} heroCurrent={!!heroTitle && t.id === heroTitle.id && t.kind === heroTitle.kind} />)}
        {all && <BrowseAll name={name} to={all} />}
      </div>
    </section>
  )
}

/** The hero before moss has answered: its frame, so the page fills in rather than jumping. It is labelled Loading. */
export function HeroLoading({ sectionRef }: { sectionRef?: RefObject<HTMLElement | null> }) {
  return <Hero sectionRef={sectionRef} label="Loading" art="var(--skeleton)" hue={0}>
    <p className="hero-eyebrow"><SkeletonBar width={96} /></p>
    <h1><SkeletonBar width="min(420px, 60%)" className="hm-sk-title" /></h1>
    <p className="hero-meta"><SkeletonBar width={220} /></p>
    <p className="hero-eyebrow"><SkeletonBar width="min(520px, 90%)" /></p>
    <HeroActions><SkeletonBar className="hm-sk-btn" /><SkeletonBar className="hm-sk-btn hm-sk-btn--details" /><SkeletonBar className="hm-sk-btn hm-sk-btn--icon" /></HeroActions>
  </Hero>
}

function LoadingCard() {
  return <div className="hm-card" aria-hidden="true">
    <PosterArt className="hm-art"><span className="hm-image-loading sk" /></PosterArt>
    <span className="hm-cap"><SkeletonBar width="75%" className="hm-sk-line" /><SkeletonBar width="45%" /></span>
  </div>
}

function DeferredShelfContent({ row, scope, visibleRef, heroTitle }: { row: DeferredRow; scope: string; visibleRef: RefObject<boolean>; heroTitle?: Title }) {
  const client = useQueryClient()
  const queueKey = `${scope}:${row.kind}:${row.id}`
  const result = useQuery({
    queryKey: deferredRowKey(scope, row),
    queryFn: () => scheduleRow(queueKey, visibleRef.current, async () => {
      const items = await fetchDeferredRow(row, visibleRef.current ? 'high' : 'low')
      // Keep inactive rows bounded in memory; the first Home rows use separate pinned queries.
      window.setTimeout(() => {
        const inactive = client.getQueryCache().findAll({ queryKey: DEFERRED_ROW_KEY, type: 'inactive' })
          .sort((a, b) => b.state.dataUpdatedAt - a.state.dataUpdatedAt)
        for (const query of inactive.slice(24)) client.removeQueries({ queryKey: query.queryKey, exact: true })
      }, 0)
      return items
    }),
    initialData: () => savedCards(scope, row),
    initialDataUpdatedAt: 0,
    staleTime: 60_000,
    gcTime: 5 * 60_000,
  })
  return result.data ? result.data.length > 0 && <Shelf name={row.name} items={result.data} all={row.to} heroTitle={heroTitle} /> : result.isError
    ? <section className="hm-shelf"><h2>{row.name}</h2><p>Couldn’t load this row. <button type="button" className="btn" onClick={() => void result.refetch()}>Retry</button></p></section>
    : <section className="hm-shelf" aria-busy="true"><h2>{row.name}</h2><div className="hm-row hm-row--sk">{Array.from({ length: 8 }, (_, i) => <LoadingCard key={i} />)}</div></section>
}

/** The slot preserves a shelf's height while its cards are outside the scroll buffer. A shelf that is `inView` when the page
    opens is drawn in the first frame: one that waits for the observer comes in later and moves the rows under it down. */
export function DeferredShelf({ row, scope, heroTitle, inView = false }: { row: DeferredRow; scope: string; heroTitle?: Title; inView?: boolean }) {
  const host = useRef<HTMLDivElement>(null)
  const [near, setNear] = useState(() => inView || typeof IntersectionObserver === 'undefined' || pendingCardShelf() === row.name)
  const [visible, setVisible] = useState(inView)
  const [height, setHeight] = useState<number>()
  const inBuffer = useRef(false)
  const visibleRef = useRef(inView)
  const queueKey = `${scope}:${row.kind}:${row.id}`
  useEffect(() => { prioritizeRow(queueKey, visible) }, [queueKey, visible])
  useEffect(() => {
    const el = host.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const root = el.closest<HTMLElement>('.canvas')
    const buffer = new IntersectionObserver(([entry]) => {
      if (!entry) return
      inBuffer.current = entry.isIntersecting
      setNear(entry.isIntersecting || el.contains(document.activeElement) || pendingCardShelf() === row.name)
    }, { root, rootMargin: `${root?.clientHeight || window.innerHeight}px 0px` })
    const viewport = new IntersectionObserver(([entry]) => { if (entry) { visibleRef.current = entry.isIntersecting; setVisible(entry.isIntersecting) } }, { root })
    buffer.observe(el)
    viewport.observe(el)
    return () => { buffer.disconnect(); viewport.disconnect() }
  }, [row.name])
  useLayoutEffect(() => {
    const el = host.current
    if (!el || !near || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => setHeight(el.getBoundingClientRect().height))
    observer.observe(el)
    return () => observer.disconnect()
  }, [near])
  return <div ref={host} className="hm-deferred-shelf" data-row-key={`${row.kind}:${row.id}`} data-near={near || undefined} data-empty={height === 0 || undefined} style={!near && height !== undefined ? { height } : undefined} onBlur={(event) => {
    if (!inBuffer.current && !event.currentTarget.contains(event.relatedTarget)) setNear(false)
  }}>
    {near && <DeferredShelfContent row={row} scope={scope} visibleRef={visibleRef} heroTitle={heroTitle} />}
  </div>
}

/** `preview` shows the card under the pointer or the focus in the hero. Without a hero there is none. */
export function ContinueShelf({ items, preview, featured }: { items: Title[]; preview?: Preview; featured?: Title }) {
  return <section className="hm-shelf"><h2>Continue Watching</h2><div className="hm-row" data-hero-row={featured ? true : undefined}>
    {items.map((t) => <Card key={t.playId ?? t.id} t={t} wide preview={preview} reveal fade shelf="Continue Watching" heroCurrent={t.id === featured?.id && t.kind === featured.kind} />)}
  </div></section>
}

/** How long Home waits for the person's layout before it shows that it is loading (ms). */
const LAYOUT_WAIT_MS = 300

/** Rows with no names, for a Home whose layout is on its way: they say nothing about which rows there are, or about the
    banner. A fast answer comes before them, so they do not flash. */
export function LayoutWaits() {
  const slow = useElapsed(LAYOUT_WAIT_MS)
  return slow && Array.from({ length: FIRST_ROWS }, (_, i) => <ShelfLoading key={i} />)
}

/** A shelf before moss has answered: card-shaped blocks at the size of the cards. */
export function ShelfLoading() {
  return (
    <section className="hm-shelf" aria-hidden="true">
      <h2><SkeletonBar width={160} className="hm-sk-name" /></h2>
      <div className="hm-row hm-row--sk">
        {Array.from({ length: 10 }, (_, i) => (
          <div key={i} className="hm-card">
            <span className="hm-art hm-art--sk sk" />
            <span className="hm-cap"><SkeletonBar width="75%" className="hm-sk-line" /><SkeletonBar width="45%" /></span>
          </div>
        ))}
      </div>
    </section>
  )
}
