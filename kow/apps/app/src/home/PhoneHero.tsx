// The Home hero at phone width. One track holds the previous, the current and the next page, each complete (backdrop,
// clear art, facts, buttons). The track follows the finger and slides as one piece, so no page fades out, fades in
// or mounts again during a swipe or an auto-advance. Each page reads its own details: a page shows its title text and
// buttons at once, and the backdrop, the clear art and the overview fill in where they are when they arrive.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from 'react'
import { Link, useNavigate } from 'react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { HeroButton, HeroIconButton, InfoIcon, PlayIcon, reducedMotion, useTapPress } from '@kow/shared'
import { playVerb, wash, type Title } from './model'
import { heroBackdropSrc, heroLogoSrc, heroReadyQuery } from './heroReady'
import { useHeroSwipe } from './heroSwipe'
import { useBackdropScroll } from '../phone/backdropScroll'
import './PhoneHero.css'

/** How long a page shows before the next one turns in (ms). */
export const HERO_AUTO_MS = 8000

/** The pages the track holds around `index`: the neighbours, and the first page after the last one (for the
    auto-advance, which wraps; a swipe stops at the ends). Each title is in the list once. */
export function trackPages(row: readonly Title[], index: number): { pages: { t: Title; wrap?: boolean }[]; slot: number } {
  const pages: { t: Title; wrap?: boolean }[] = []
  if (index > 0) pages.push({ t: row[index - 1]! })
  const slot = pages.length
  pages.push({ t: row[index]! })
  if (index < row.length - 1) pages.push({ t: row[index + 1]! })
  else if (row.length > 2) pages.push({ t: row[0]!, wrap: true })
  return { pages, slot }
}

/** Which way the auto-advance turns from `index`: forward, except from the last page of two, where the first page
    is the previous one. */
export function autoDirection(length: number, index: number): 1 | -1 {
  return length === 2 && index === 1 ? -1 : 1
}

export function PhoneHero({ row, index, sectionRef, onIndex, onPlay }: {
  row: readonly Title[]
  index: number
  sectionRef: RefObject<HTMLElement | null>
  onIndex: (index: number) => void
  onPlay: (t: Title) => void
}) {
  const current = row[index]!
  const { pages, slot } = trackPages(row, index)
  const live = useRef({ row, index, onIndex })
  useEffect(() => { live.current = { row, index, onIndex } })
  const [held, setHeld] = useState(false)
  // A page whose overview is open holds the auto-advance, so the text does not slide away while it is read.
  const [reading, setReading] = useState(false)
  const swipeable = row.length > 1

  const step = useCallback((direction: number) => {
    const { row: r, index: i, onIndex: go } = live.current
    go((i + direction + r.length) % r.length)
  }, [])
  const pageKey = `${current.kind}:${current.id}`
  // The wrapped page shows only while the track turns to it: a new page ends that, also one that came another way.
  useLayoutEffect(() => { sectionRef.current?.removeAttribute('data-wrapping') }, [sectionRef, pageKey])
  const turn = useHeroSwipe(sectionRef, {
    enabled: swipeable,
    hasPrevious: index > 0,
    hasNext: index < row.length - 1,
    pageKey,
    onStep: step,
    onHold: setHeld,
  })
  useBackdropScroll(sectionRef, true)

  // The auto-advance: the same track and the same slide as a swipe. Off while a finger is down and under reduced motion.
  useEffect(() => {
    if (!swipeable || held || reading) return
    const timer = window.setTimeout(() => {
      if (reducedMotion()) return
      const direction = autoDirection(row.length, index)
      if (direction === 1 && index === row.length - 1) sectionRef.current?.setAttribute('data-wrapping', '')
      if (!turn(direction)) sectionRef.current?.removeAttribute('data-wrapping')
    }, HERO_AUTO_MS)
    return () => window.clearTimeout(timer)
  }, [swipeable, held, reading, index, row.length, turn, sectionRef])

  return (
    <section ref={sectionRef} data-sideways="" className="hero ph-hero" tabIndex={-1} aria-roledescription="carousel" aria-label={`${current.resume ? playVerb(current) : 'Featured'} ${current.title}`}>
      <div className="ph-track" style={{ '--ph-slot': slot } as CSSProperties}>
        {pages.map((p, i) => <Page key={`${p.t.kind}:${p.t.id}`} t={p.t} current={i === slot} wrap={p.wrap} onPlay={onPlay} onReading={setReading} />)}
      </div>
      {row.length > 1 && (
        <div className="hm-pages ph-pages" aria-hidden="true">
          {row.map((t, i) => <i key={`${t.kind}:${t.id}`} data-on={i === index || undefined} />)}
        </div>
      )}
    </section>
  )
}

function Page({ t, current, wrap, onPlay, onReading }: { t: Title; current: boolean; wrap?: boolean; onPlay: (t: Title) => void; onReading: (open: boolean) => void }) {
  const client = useQueryClient()
  const navigate = useNavigate()
  // Neighbours read theirs too, so they are ready before they slide in.
  const { data: ready } = useQuery(heroReadyQuery(client, t))
  const r = t.resume
  const facts = [r?.label, t.year || undefined, t.genres.join(', ') || undefined].filter(Boolean).join(' · ')
  const overview = ready?.detail?.overview
  const [logoFailed, setLogoFailed] = useState(false)
  const logo = ready?.logo && !logoFailed ? heroLogoSrc(ready.logo) : undefined
  const backdrop = ready && (ready.backdrop ? `url("${heroBackdropSrc(ready.backdrop)}")` : wash(t.hue))
  // A neighbour is hidden from screen readers and out of the tab order, but not inert: some browsers draw inert content
  // dimmed, and the page coming in must look and work as it will once it is current. The heading stays one element, so
  // the clear art is not mounted again when the page becomes current.
  const skip = current ? undefined : -1
  // The link stretches over the page, so a tap anywhere that opens the title presses the clear art.
  const name = useRef<HTMLAnchorElement>(null)
  useTapPress(name, '.ph-name-box')
  // The overview shows two lines; a tap opens the whole text and a second tap closes it. A page that slides away closes.
  const [open, setOpen] = useState(false)
  // The blurred copy of the picture is added on the first open and then stays, so it can also fade out.
  const [calm, setCalm] = useState(false)
  if (open && !calm) setCalm(true)
  const [wasCurrent, setWasCurrent] = useState(current)
  if (current !== wasCurrent) {
    setWasCurrent(current)
    if (!current) setOpen(false)
  }
  useEffect(() => { if (current) onReading(open) }, [current, open, onReading])
  return (
    <div className="ph-page" data-current={current || undefined} data-wrap={wrap || undefined} data-reading={open || undefined} aria-hidden={!current || undefined}>
      {/* The frame stays put and carries the fade into the ground; only the picture inside it moves with the scroll, so
          the bottom never shows an edge (as on the title sheet). */}
      <div className="ph-art" aria-hidden="true">
        <div className="ph-pic" style={{ backgroundImage: backdrop }}>
          {calm && <div className="ph-calm"><div className="ph-calm-img" style={{ backgroundImage: backdrop }} /></div>}
        </div>
        <div className="ph-scrim" />
      </div>
      <div className="ph-copy">
        <Link ref={name} className="ph-name" to={`/title/${t.id}`} tabIndex={skip}>
          <h1 className="ph-name-box">
            {logo ? <img className="ph-logo" src={logo} alt={t.title} draggable={false} onError={() => setLogoFailed(true)} /> : <span className="ph-name-text">{t.title}</span>}
          </h1>
        </Link>
        {facts && <p className="ph-facts">{facts}</p>}
        {overview && (
          <button type="button" className="ph-lede" data-open={open || undefined} aria-expanded={open} tabIndex={skip} onClick={() => setOpen(!open)}>
            <span>{overview}</span>
          </button>
        )}
        <div className="ph-actions">
          {t.playable !== false && (
            <HeroButton primary data-hero-play tabIndex={skip} onClick={() => onPlay(t)}>
              <PlayIcon filled />{playVerb(t)}{r?.label ? ` · ${r.label}` : ''}
            </HeroButton>
          )}
          <HeroIconButton label="Details" data-hero-details tabIndex={skip} onClick={() => void navigate(`/title/${t.id}`)}><InfoIcon /></HeroIconButton>
        </div>
      </div>
    </div>
  )
}
