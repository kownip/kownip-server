import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react'
import { Link, useNavigate } from 'react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { WIDE_QUERY, HeroActions, HeroButton, Hero, HeroTitle, InfoIcon, PlayIcon, isKeyboardInput, openingReady, useAuth, scrollBehavior } from '@kow/shared'
import { ChromeProvider, type Chrome } from './chrome'
import { useHeroIntent } from './heroIntent'
import { FIRST_ROWS, orderedRows, useContinueWatching, useDeferredRows, useHomeRows, type DeferredRow, type HomeRow } from './useHomeRows'
import { useHomeLayout } from './layout'
import { CONTINUE_ROW, isRowShown, rowKey } from './rowOrder'
import { homeScope } from './homeCopy'
import { useSaveHomeCopy } from './useSaveHomeCopy'
import { isDropped } from '../title/dropTitle'
import { MAX_ROW, playVerb, wash, type Title } from './model'
import { chooseFeatured } from './heroChoice'
import { useCardSize } from '../cardSize'
import { SetItemAnswers } from '../watch-party/roomPlay'
import { useHomeScopes } from './homeScopes'
import { usePhoneLayout } from '../phone/PhoneChrome'
import { heroBackdropSrc, heroLogoSrc, heroPictures, heroReadyQuery, picturesOf, seedHeroes, type ReadyHero } from './heroReady'
import { heroArtQuery } from '../queries/titles'
import { PhoneHero } from './PhoneHero'
import { HomeEmpty } from './HomeEmpty'
import './HomePage.css'
import '../phone/backdropScroll.css'
import { ContinueShelf, DeferredShelf, HERO_HOVER_DWELL_MS, HeroLoading, LayoutWaits, SAFARI_FOCUS_DWELL_MS, Shelf, ShelfLoading, usePlayTitle } from './page/shelves'
import { TopBar } from './page/TopBar'

let returningHero: { title: Title; target: 'hero' | 'play' } | undefined

function Billboard({ t, sectionRef, next, previous, onNext, onPrevious, slide, ready }: { ready: ReadyHero; t: Title; sectionRef: RefObject<HTMLElement | null>; next?: Title; previous?: Title; onNext?: () => void; onPrevious?: () => void; slide?: { direction: number; sequence: number } }) {
  const navigate = useNavigate()
  const { play: playTitle } = usePlayTitle()
  const { detail, logo } = ready
  const r = t.resume
  const meta = [r?.label, t.year || undefined, t.genres.join(', ') || undefined].filter(Boolean).join(' · ')
  return (
    <Hero sectionRef={sectionRef} slide={slide} label={`${r ? playVerb(t) : 'Featured'} ${t.title}`} onNext={onNext} nextLabel={next ? `Next: ${next.title}` : undefined} onPrevious={onPrevious} previousLabel={previous ? `Previous: ${previous.title}` : undefined} art={ready.art ?? wash(t.hue)} hue={t.hue} carouselPrevious={previous && <CarouselPreview t={previous} />} carouselNext={next && <CarouselPreview t={next} />}>
      {!r && <p className="hero-eyebrow">Just Added</p>}
      <Link className="hm-hero-title" to={`/title/${t.id}`}><HeroTitle key={logo} title={t.title} src={heroLogoSrc(logo)} /></Link>
      {meta && <p className="hero-meta">{meta}</p>}
      {r && <p className="hm-left">{r.at > 0 && <i className="hm-bar-progress"><i style={{ width: `${r.pos * 100}%` }} /></i>}{r.left}</p>}
      {/* The billboard keeps to the title's one-line tagline (TMDB's short description); the overview is on the title page. */}
      {detail?.tagline && <p className="hero-lede hm-tagline">{detail.tagline}</p>}
      <HeroActions>
        {t.playable !== false && <HeroButton primary data-hero-play onClick={() => {
          const target = document.activeElement === sectionRef.current ? 'hero' : 'play'
          void playTitle(t, undefined, () => { returningHero = { title: t, target } })
        }}><PlayIcon filled />{playVerb(t)}{r?.label ? ` ${r.label}` : ''}</HeroButton>}
        <HeroButton data-hero-details aria-label="Details" onClick={() => navigate(`/title/${t.id}`)}><InfoIcon /><span>Details</span></HeroButton>
      </HeroActions>
    </Hero>
  )
}

function CarouselPreview({ t }: { t: Title }) {
  const { data } = useQuery({ ...heroArtQuery(t), enabled: !t.hero })
  const pictures = picturesOf(t.hero ?? data)
  const backdrop = heroBackdropSrc(pictures.backdrop)
  const logo = heroLogoSrc(pictures.logo)
  const meta = [t.resume?.label, t.year, t.genres.join(', ')].filter(Boolean).join(' · ')
  return <><div className="hero-fill" style={{ '--hh': t.hue } as CSSProperties}><div className="hero-art hero-blur" style={{ background: backdrop ? `url("${backdrop}") center / cover` : wash(t.hue) }} /><div className="hero-art hero-wide-blur" style={{ background: `${backdrop ? `url("${backdrop}")` : wash(t.hue)} 35% center / 115% 100% no-repeat` }} /><div className="hero-art hero-picture" style={{ background: backdrop ? `url("${backdrop}") right center / auto 100% no-repeat` : wash(t.hue) }} /><div className="hero-scrim" /></div><div className="hero-copy">{!t.resume && <p className="hero-eyebrow">Just Added</p>}<HeroTitle title={t.title} src={logo} />{meta && <p className="hero-meta">{meta}</p>}</div></>
}

/** What a Home body is built from: the rows its hero steps through and the shelves under it. */
export interface HomeData {
  /** What the person can resume: the hero shows it, and the Continue watching row if `order` has that row. */
  resuming: Title[]
  resumeReady: boolean
  /** moss's rows that have titles and load at once. The hero takes the first one when there is nothing to resume. */
  rows: HomeRow[]
  rowsReady: boolean
  /** Of moss's rows, the ones that load at once and are not here yet. */
  waiting: ReadonlySet<string>
  /** The shelves that are on, from the top to the bottom. */
  order: DeferredRow[]
  /** The rows of moss (their ids) that load at once; the other shelves load when they come near. */
  first: ReadonlySet<string>
  /** False while more shelves may follow the ones in `order`. */
  orderReady: boolean
  scope: string
}

/** The page's `main`. Inside another page's `main` (the library page's) it is a plain div, since a page has one. */
function Main({ embedded, children }: { embedded?: boolean; children: ReactNode }) {
  return embedded ? <div className="hm-main">{children}</div> : <main className="hm-main">{children}</main>
}

/** Where the hero is the page's backdrop with the first shelf over its foot (HomePage.css, `--wide`). */
function useBackdropHero(embedded?: boolean) {
  const [wide, setWide] = useState(() => !embedded && !!window.matchMedia?.(WIDE_QUERY).matches)
  useEffect(() => {
    const media = window.matchMedia?.(WIDE_QUERY)
    const update = () => setWide(!embedded && !!media?.matches)
    update()
    media?.addEventListener?.('change', update)
    return () => media?.removeEventListener?.('change', update)
  }, [embedded])
  return wide
}

/** The first shelf that has something to show (the same selector is in HomePage.css). A shelf that loads when it comes near
    has a slot around it, which is empty when the shelf has no titles. */
const FIRST_SHELF = '.hm-main > :nth-child(1 of .hm-shelf, .hm-deferred-shelf:not([data-near]:empty, [data-empty]))'

/** Where the hero is the backdrop, the first shelf sits over its foot and the hero's text must end above it. The shelf's
    height depends on the row (posters or wide cards), the card size and the window, so it is measured: `--shelf-h` on
    the page is the first shelf's height with its bottom margin, kept current as shelves load and resize. */
function useFirstShelfHeight(page: RefObject<HTMLElement | null>, active: boolean) {
  useLayoutEffect(() => {
    const root = page.current
    if (!active || !root || typeof ResizeObserver === 'undefined') return
    let shelf: Element | null = null
    // Its margin counts too: the shelf's bottom margin is the space between it and the hero's bottom edge.
    const shelves = new ResizeObserver(() => { if (shelf) root.style.setProperty('--shelf-h', `${shelf.getBoundingClientRect().height + parseFloat(getComputedStyle(shelf).marginBottom)}px`) })
    const find = () => {
      const first = root.querySelector(FIRST_SHELF)
      if (first === shelf) return
      if (shelf) shelves.unobserve(shelf)
      shelf = first
      if (shelf) shelves.observe(shelf)
      else root.style.removeProperty('--shelf-h')
    }
    // The first shelf changes as rows load (Continue watching may arrive after the others, a slot may turn out empty).
    const rows = new MutationObserver(find)
    const main = root.querySelector('.hm-main')
    if (main) rows.observe(main, { childList: true, subtree: true })
    find()
    return () => { rows.disconnect(); shelves.disconnect(); root.style.removeProperty('--shelf-h') }
  }, [page, active])
}

/** The body of a Home-style page: the hero and the shelves, from `data`. `top` is the bar above it (the front page's top
    bar). With `hero` off there is no billboard: nothing asks for its details or its pictures, and the first shelf starts
    under the bar. */
export function HomeBody({ chrome, data, top, embedded, hero: showHero = true }: { chrome: Chrome; data: HomeData; top?: ReactNode; embedded?: boolean; hero?: boolean }) {
  const skipHeroKeyboard = useBackdropHero(embedded)
  const returning = useRef(returningHero)
  const size = useCardSize()
  const [hovered, setHovered] = useState<Title | undefined>(() => (showHero ? returningHero?.title : undefined)) // the hero follows the continue-watching card last hovered or focused
  const [slide, setSlide] = useState<{ direction: number; sequence: number }>()
  const pendingStep = useRef<Title | undefined>(undefined)
  const hero = useRef<HTMLElement>(null)
  const page = useRef<HTMLDivElement>(null)
  const { play: playHero } = usePlayTitle()
  const client = useQueryClient()
  const previewRequest = useRef(0)
  const pointerPreviewRequest = useRef<number | undefined>(undefined)
  const focusPreviewRequest = useRef<number | undefined>(undefined)
  useEffect(() => {
    const pending = previewRequest
    const mode = () => { if (isKeyboardInput()) { pending.current++; pendingStep.current = undefined } }
    document.addEventListener('kow:input-mode', mode)
    return () => { pending.current++; document.removeEventListener('kow:input-mode', mode) }
  }, [])
  useHomeScopes(page, skipHeroKeyboard || !showHero)
  useFirstShelfHeight(page, skipHeroKeyboard && showHero)
  const { resuming, resumeReady, rows, rowsReady, waiting, order, first, orderReady, scope } = data
  const heroRow = (resuming.length > 0 ? resuming : rows[0]?.items ?? []).slice(0, MAX_ROW)
  // A title that was deleted, or that left Continue watching, leaves the hero at once, even when the person last pointed at it.
  const left = !!hovered && (isDropped(hovered.id) || (!!hovered.resume && resumeReady && !resuming.some((t) => t.id === hovered.id && t.kind === hovered.kind)))
  // What the user picked, as the row has it now: its details may have arrived since.
  const picked = hovered && !left ? (resumeReady ? heroRow.find((t) => t.id === hovered.id && t.kind === hovered.kind) : undefined) ?? hovered : undefined
  // With nothing to resume, Home chooses. A better choice waits for its hero, so that the hero crossfades to it.
  const [chosenId, setChosenId] = useState<string>()
  const choice = !showHero || picked || !resumeReady || !rowsReady || resuming.length > 0 ? undefined : chooseFeatured(heroRow, chosenId)
  const { data: choiceHero } = useQuery(heroReadyQuery(client, choice))
  if (choice && choiceHero && choice.id !== chosenId) setChosenId(choice.id)
  const chosen = (choiceHero ? undefined : heroRow.find((t) => t.id === chosenId)) ?? choice
  const featured = !showHero ? undefined : picked ?? (resumeReady ? resuming[0] : undefined) ?? (choice && chosen)
  const { data: readyHero } = useQuery(heroReadyQuery(client, featured))
  useLayoutEffect(() => {
    if (!showHero) { returning.current = undefined; returningHero = undefined; return }
    if (!returning.current || !hero.current || !readyHero) return
    const target = returning.current.target === 'hero' ? (skipHeroKeyboard ? page.current?.querySelector<HTMLElement>('.hm-row [data-hero-current] .hm-open, .hm-row .hm-open') : hero.current) : hero.current.querySelector<HTMLElement>('[data-hero-play]')
    target?.focus({ preventScroll: true })
    target?.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest' })
    returning.current = undefined
    returningHero = undefined
  }, [featured, readyHero, showHero, skipHeroKeyboard])
  // The hero's next arrow steps through the row the hero is showing from (Continue watching, else the first row), the
  // way the shelf lists it, and comes back round to the start.
  const at = featured ? heroRow.findIndex((t) => t.id === featured.id) : -1
  useLayoutEffect(() => {
    const root = page.current
    const showCurrent = () => {
      if (!isKeyboardInput() || !hero.current?.contains(document.activeElement)) return
      const row = root?.querySelector<HTMLElement>('.hm-row[data-hero-row]')
      const card = row?.querySelector<HTMLElement>('[data-hero-current]')
      if (!row || !card) return
      const bounds = row.getBoundingClientRect()
      const selected = card.getBoundingClientRect()
      const delta = selected.left < bounds.left ? selected.left - bounds.left : selected.right > bounds.right ? selected.right - bounds.right : 0
      if (delta) row.scrollBy({ left: delta, behavior: scrollBehavior() })
    }
    showCurrent()
    const el = hero.current
    el?.addEventListener('focusin', showCurrent)
    return () => el?.removeEventListener('focusin', showCurrent)
  }, [featured])
  const currentHero = useRef({ featured, heroRow })
  useLayoutEffect(() => {
    currentHero.current = { featured, heroRow }
    if (pendingStep.current?.id === featured?.id && pendingStep.current?.kind === featured?.kind) pendingStep.current = undefined
  })
  const heroRowKey = JSON.stringify(heroRow.map((t) => [t.kind, t.id]))
  useEffect(() => {
    if (!showHero || !resumeReady || !rowsReady) return
    let cancelled = false
    let idle: number | undefined
    const timer = window.setTimeout(() => {
      const start = () => {
        const { featured: current, heroRow: row } = currentHero.current
        const index = Math.max(0, row.findIndex((t) => t.id === current?.id))
        // Alternate forward and backward, wrapping just like the hero controls.
        const ordered: Title[] = []
        const seen = new Set([row[index]?.id])
        for (let distance = 1; distance < row.length; distance++) {
          for (const position of [(index + distance) % row.length, (index - distance + row.length) % row.length]) {
            const item = row[position]
            if (item && !seen.has(item.id)) { seen.add(item.id); ordered.push(item) }
          }
        }
        const preload = async () => {
          for (const item of ordered) {
            if (cancelled) return
            try {
              const pictures = await heroPictures(client, item)
              if (cancelled) return
              const urls = [heroBackdropSrc(pictures.backdrop), heroLogoSrc(pictures.logo)]
                .filter((url): url is string => !!url)
              await Promise.all(urls.map((url) => new Promise<void>((resolve) => {
                const image = new Image()
                image.fetchPriority = 'low'
                image.onload = image.onerror = () => resolve()
                image.src = url
              })))
            } catch { /* A failed background preload should not affect the page. */ }
          }
        }
        void preload()
      }
      if ('requestIdleCallback' in window) idle = window.requestIdleCallback(start, { timeout: 2000 })
      else start()
    }, 1500)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
      if (idle !== undefined) window.cancelIdleCallback(idle)
    }
  }, [client, heroRowKey, resumeReady, rowsReady, showHero])
  const preview = useHeroIntent<Title>(hero, (item, source) => {
    pendingStep.current = undefined
    const requestId = ++previewRequest.current
    pointerPreviewRequest.current = source === 'pointer' ? requestId : undefined
    focusPreviewRequest.current = source === 'focus' ? requestId : undefined
    const deferSafariFocus = source === 'focus' && skipHeroKeyboard && typeof CSS !== 'undefined' && CSS.supports('font: -apple-system-body')
    const show = () => {
      if (requestId !== previewRequest.current) return
      const current = currentHero.current
      if (current.featured && current.featured.id !== item.id && !deferSafariFocus) {
        const from = current.heroRow.findIndex((title) => title.id === current.featured?.id)
        const to = current.heroRow.findIndex((title) => title.id === item.id)
        setSlide((s) => ({ direction: from >= 0 && to >= 0 && to < from ? -1 : 1, sequence: (s?.sequence ?? 0) + 1 }))
      }
      setHovered(item)
    }
    if (currentHero.current.featured?.id === item.id) return show()
    // Load the artwork during the dwell, but only switch if the pointer stays on this card.
    const dwell = source === 'pointer' ? HERO_HOVER_DWELL_MS : deferSafariFocus ? SAFARI_FOCUS_DWELL_MS : 0
    const hoverSettled = dwell
      ? new Promise<void>((resolve) => window.setTimeout(resolve, dwell))
      : Promise.resolve()
    void Promise.all([client.fetchQuery(heroReadyQuery(client, item)), hoverSettled]).then(show)
  }, () => {
    if (pointerPreviewRequest.current === previewRequest.current) previewRequest.current++
    pointerPreviewRequest.current = undefined
  }, () => {
    if (focusPreviewRequest.current === previewRequest.current) previewRequest.current++
    focusPreviewRequest.current = undefined
  })
  const previous = heroRow.length > 1 ? heroRow[(at - 1 + heroRow.length) % heroRow.length] : undefined
  const next = heroRow.length > 1 ? heroRow[(at + 1) % heroRow.length] : undefined
  const stepHero = useCallback((direction: number) => {
    const { featured: current, heroRow: row } = currentHero.current
    if (row.length < 2) return
    const index = row.findIndex((item) => item.id === (pendingStep.current ?? current)?.id)
    const item = row[(index + direction + row.length) % row.length]
    if (!item) return
    pendingStep.current = item
    const requestId = ++previewRequest.current
    // Returning to the displayed item cancels an outstanding step without a needless slide.
    if (current?.id === item.id && current.kind === item.kind) {
      pendingStep.current = undefined
      return
    }
    void client.fetchQuery(heroReadyQuery(client, item)).then(() => {
      if (requestId !== previewRequest.current) return
      setSlide((s) => ({ direction, sequence: (s?.sequence ?? 0) + 1 }))
      setHovered(item)
    })
  }, [client])
  const hasHero = !!featured
  useEffect(() => {
    const el = hero.current
    const step = (event: Event) => stepHero((event as CustomEvent<number>).detail)
    el?.addEventListener('hero-step', step)
    return () => el?.removeEventListener('hero-step', step)
  }, [stepHero, hasHero, readyHero])
  // Phone: the hero is its own track of pages (PhoneHero), with no wait for the next page's details.
  const phone = usePhoneLayout()
  const phoneHero = phone && !embedded
  const phoneRow = at >= 0 ? heroRow : featured ? [featured] : []
  const heroWaits = showHero && !featured && (!resumeReady || !rowsReady || (!orderReady && heroRow.length === 0))
  // The row that the hero shows, when it is one of moss's: its card is marked there, wherever the row is.
  const heroSource = resuming.length === 0 && rows[0] ? rows[0].id : undefined
  const shelf = (row: DeferredRow, place: number) => {
    const key = rowKey(row)
    if (key === CONTINUE_ROW) return resuming.length > 0 ? <ContinueShelf key={key} items={resuming} preview={showHero ? preview : undefined} featured={featured} /> : !resumeReady && <ShelfLoading key={key} />
    const heroTitle = row.kind === 'row' && row.id === heroSource ? featured : undefined
    if (row.kind !== 'row' || !first.has(row.id)) return <DeferredShelf key={key} row={row} scope={scope} heroTitle={heroTitle} inView={place < FIRST_ROWS} />
    const loaded = rows.find((r) => r.id === row.id)
    return loaded ? <Shelf key={key} name={loaded.name} items={loaded.items} heroTitle={heroTitle} /> : waiting.has(row.id) && <ShelfLoading key={key} />
  }
  // It looks at the libraries itself. It stays while they load again, because each new one asks for them again after a failure.
  const empty = resumeReady && rowsReady && resuming.length === 0 && rows.length === 0
  const allOff = orderReady && order.length === 0
  return (
    <ChromeProvider value={chrome}>
      <div ref={page} className={embedded ? 'hm hm--embedded' : 'hm'} data-size={size} data-skin={chrome.skin} data-bare={!showHero || undefined} data-no-rows={allOff || undefined}>
        {top}
        <Main embedded={embedded}>
          {heroWaits && <div aria-busy="true"><HeroLoading /></div>}
          {featured && phoneHero && <PhoneHero row={phoneRow} index={Math.max(0, at)} sectionRef={hero} onIndex={(i) => setHovered(phoneRow[i])} onPlay={(t) => void playHero(t)} />}
          {featured && !phoneHero && (readyHero ? <Billboard t={featured} sectionRef={hero} slide={slide} ready={readyHero} next={next} previous={previous} onNext={next && (() => stepHero(1))} onPrevious={previous && (() => stepHero(-1))} /> : <div aria-busy="true"><HeroLoading sectionRef={hero} /></div>)}
          {empty && (allOff || order.length > 0) && <HomeEmpty order={order} />}
          {order.map(shelf)}
          {!orderReady && <ShelfLoading />}
        </Main>
      </div>
    </ChromeProvider>
  )
}

const NO_ROWS: ReadonlySet<string> = new Set()

/** The post-sign-in front page: everything on it comes from moss. `chrome` decides how the glass pieces are drawn. */
export function HomePage({ chrome }: { chrome: Chrome }) {
  const { state } = useAuth()
  const client = useQueryClient()
  const scope = homeScope(state.status === 'signedIn' ? state.user.id : '')
  const size = useCardSize()
  const [layout] = useHomeLayout()
  const { known, heroBanner, customOrder, shownRows } = layout
  const { shelves, ready: orderReady } = useDeferredRows(scope)
  const { rows: order, first } = useMemo(() => orderedRows({ custom: customOrder, shownRows, shelves, ready: orderReady }), [customOrder, orderReady, shelves, shownRows])
  // The hero shows what the person can resume, also when the row is off. With both off nothing asks for the list.
  const { items: resuming, ready: resumeReady } = useContinueWatching(scope, known && (heroBanner || isRowShown(shownRows, CONTINUE_ROW)))
  const { rows, ready: rowsReady, waiting } = useHomeRows(scope, known ? first : NO_ROWS, known && heroBanner && resumeReady && resuming.length === 0)
  useState(() => seedHeroes(client, scope))
  useSaveHomeCopy(scope, customOrder, shownRows)
  // With its first titles, or with nothing left to wait for, there is something to see.
  const shows = known && (resuming.length > 0 || rows.length > 0 || (resumeReady && rowsReady && orderReady))
  useEffect(() => { if (shows) openingReady() }, [shows])
  // Not a banner and not a named row: it can be one that the person turned off. The rows are where they are without a banner.
  if (!known) return <ChromeProvider value={chrome}><div className="hm" data-size={size} data-skin={chrome.skin} data-bare><TopBar /><main className="hm-main" aria-busy="true"><LayoutWaits /></main></div></ChromeProvider>
  return <><SetItemAnswers /><HomeBody chrome={chrome} top={<TopBar />} hero={heroBanner} data={{ resuming, resumeReady, rows, rowsReady, waiting, order, first, orderReady, scope }} /></>
}
