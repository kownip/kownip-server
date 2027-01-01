import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { PauseIcon, PlayIcon, reducedMotion, useAuth } from '@kow/shared'
import { demoEpisodesQuery } from '../queries/demoEpisodes'
import { PhoneEpisodeRow, episodeSwipe } from '../title/detail/PhoneEpisode'
import { art, type EpisodeListItem } from '../title/detail/model'
import { type SwipeChoice, type SwipeChoices, type SwipeHand } from '../title/SwipeRow'
import { sheetStillSrc } from '../title/titleImages'
import { useSwipes, type SwipeAction } from '../title/swipeActions'
import './SwipeDemo.css'

type Reach = 'short' | 'long'
const REACHES: Reach[] = ['short', 'long']

/** Shown until the real episodes load, and in a library with no episodes. */
const standIn = (number: number): EpisodeListItem => ({
  id: `demo-${number}`, series_id: 'demo', season_number: 1, number, title: `Episode ${number}`, air_date: '2026-01-15',
  overview: 'A short summary of the episode, on two lines at most.', availability: 'available', playable: true, files: [],
})
const STAND_INS = [standIn(1), standIn(2)]

/** The example is part watched, so Play or resume and Play from beginning differ. */
const PART = 0.4
const progressOf = (id: string, watched: boolean) => ({ item_id: id, position_ms: PART * 1_440_000, duration_ms: 1_440_000, watched, updated_at: '' })

const SHORT_PULL = 104
const longPull = (width: number) => Math.max(150, width * 0.66)
const calm = reducedMotion
const nothing = () => {}
/** How a hand moves from one place to another: it starts and stops gently, and is fastest in the middle (minimum jerk). */
const reachOut = (t: number) => t * t * t * (10 - 15 * t + 6 * t * t)

/** What the swipes one way do, played over and over on a real episode: a finger pulls the row a little and lets go, then
    most of the way. It is the phone's own row and swipe, so the distances, the icons and the spring back are the real
    ones; only what the action does is acted out. It plays while it is in view. */
export function SwipeDemo({ dir }: { dir: 'left' | 'right' }) {
  const swipes = useSwipes()
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  const found = useQuery(demoEpisodesQuery())
  const [ep, next] = found.data?.length ? found.data : STAND_INS
  const [playing, setPlaying] = useState(() => !calm())
  const [reach, setReach] = useState<Reach>('short')
  /** What the last swipe did, and whether it is acted out now (it is kept while it fades away). */
  const [last, setLast] = useState<{ action: SwipeAction; on: boolean }>()
  const did = last?.on ? last.action : undefined
  const hand = useRef<SwipeHand>(null)
  const screen = useRef<HTMLDivElement>(null)
  const finger = useRef<HTMLSpanElement>(null)

  const actions: Record<Reach, SwipeAction> = { short: swipes[`${dir}-short`], long: swipes[`${dir}-long`] }
  const choiceOf = (action: SwipeAction): SwipeChoice | undefined => {
    const run = () => setLast({ action, on: true })
    return episodeSwipe(action, ep!, progressOf(ep!.id!, false), { start: run, toggleWatched: run, search: admin ? run : undefined })
  }
  const short = choiceOf(actions.short)
  const long = choiceOf(actions.long)
  const choices: SwipeChoices = dir === 'left' ? { leftShort: short, leftLong: long } : { rightShort: short, rightLong: long }
  const ready = !found.isPending

  // A changed choice starts the demo again, at the swipe that changed.
  const drawn = useRef(actions)
  const firstReach = useEffectEvent((): Reach => {
    const changed = REACHES.find((r) => drawn.current[r] !== actions[r])
    drawn.current = actions
    return changed ?? 'short'
  })

  useEffect(() => {
    const box = screen.current
    const dot = finger.current
    if (!box || !dot || !ready) return
    const sign = dir === 'left' ? -1 : 1
    const reachNow = firstReach()
    setReach(reachNow)
    if (!playing) {
      const pose = requestAnimationFrame(() => hand.current?.pull(sign * (reachNow === 'long' ? longPull(box.clientWidth) : SHORT_PULL)))
      const swiper = hand.current
      return () => { cancelAnimationFrame(pose); swiper?.cancel() }
    }
    const row = box.querySelector<HTMLElement>('.td-pep')
    if (!row || typeof IntersectionObserver !== 'function') return
    let alive = true
    let timer = 0
    let frame = 0
    let wake = () => {}
    let inView = false
    const watch = new IntersectionObserver((entries) => {
      inView = entries.at(-1)!.isIntersecting
      if (inView) wake()
    }, { threshold: 0.6 })
    watch.observe(box)
    const seen = () => (inView ? Promise.resolve() : new Promise<void>((done) => { wake = done }))
    // A stopped demo's promises never settle, so its loop ends where it is.
    const wait = (ms: number) => new Promise<void>((done) => { timer = window.setTimeout(done, ms) })
    const drag = (ms: number, step: (t: number) => void) => new Promise<void>((done) => {
      const from = performance.now()
      const tick = (now: number) => {
        const t = Math.min(1, Math.max(0, (now - from) / ms))
        step(t)
        if (t < 1) frame = requestAnimationFrame(tick)
        else done()
      }
      frame = requestAnimationFrame(tick)
    })
    const play = async () => {
      for (let now = reachNow; alive; now = now === 'short' ? 'long' : 'short') {
        setReach(now)
        setLast((was) => was && { ...was, on: false })
        await wait(700)
        await seen()
        const width = row.offsetWidth
        const far = now === 'long' ? longPull(width) : SHORT_PULL
        const x0 = dir === 'left' ? width * 0.86 : width * 0.14
        const y0 = row.offsetTop + row.offsetHeight * 0.56
        const at = (dx: number, dy: number) => { dot.style.translate = `${row.offsetLeft + x0 + dx}px ${y0 + dy}px` }
        at(0, 0)
        dot.dataset.down = ''
        await wait(320)
        await drag(now === 'long' ? 1000 : 620, (t) => {
          const dx = sign * far * reachOut(t)
          // A thumb moves in a shallow arc.
          at(dx, -6 * Math.sin(Math.PI * t))
          hand.current?.pull(dx)
        })
        await wait(520)
        delete dot.dataset.down
        hand.current?.release()
        await wait(2300)
      }
    }
    void play()
    const swiper = hand.current
    return () => {
      alive = false
      watch.disconnect()
      window.clearTimeout(timer)
      cancelAnimationFrame(frame)
      delete dot.dataset.down
      swiper?.cancel()
      setLast((was) => was && { ...was, on: false })
    }
  }, [dir, playing, ready, actions.short, actions.long])

  const said = (r: Reach) => {
    const own = r === 'short' ? short : long
    if (own) return own.label
    if (actions[r] === 'search') return 'Nothing (administrators only)'
    return r === 'long' && short ? `${short.label}, as the short swipe` : 'Nothing'
  }
  const starts = did === 'play' || did === 'restart'
  return (
    <div className="pf-swipe">
      <div ref={screen} className="pf-swipe-screen" data-material="well" data-ready={ready || undefined} aria-hidden="true" inert>
        <ul className="pf-swipe-list">
          <PhoneEpisodeRow ep={ep!} progress={progressOf(ep!.id!, did === 'watched')} searching={did === 'search'} onOpen={nothing} swipes={choices} hand={hand} />
          <PhoneEpisodeRow ep={next!} onOpen={nothing} />
        </ul>
        <div className="pf-swipe-play" data-on={starts || undefined} style={{ background: art(ep!.id!, sheetStillSrc(ep!.still_url ?? ep!.thumb_url)) }}>
          <span className="pf-swipe-play-copy"><PlayIcon filled />{last?.action === 'restart' ? 'Playing from the beginning' : 'Resuming where you left off'}</span>
          <i className="pf-swipe-bar"><i style={{ scale: `${last?.action === 'restart' ? 0.01 : PART} 1` }} /></i>
        </div>
        <span ref={finger} className="pf-swipe-finger" />
      </div>
      <div className="pf-swipe-side">
        <dl className="pf-swipe-says">
          {REACHES.map((r) => (
            <div key={r} data-now={reach === r || undefined}>
              <dt>{r === 'short' ? 'Short Swipe' : 'Long Swipe'}</dt>
              <dd>{said(r)}</dd>
            </div>
          ))}
        </dl>
        <button type="button" className="icon-btn" aria-label={`${playing ? 'Pause' : 'Play'} the swipe ${dir} preview`} onClick={() => setPlaying(!playing)}>
          {playing ? <PauseIcon /> : <PlayIcon />}
        </button>
      </div>
    </div>
  )
}
