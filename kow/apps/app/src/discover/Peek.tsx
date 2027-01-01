// What a tile says of its title when a mouse rests on it: the wide picture, the score and a few lines. It is a picture over the
// page that takes no click: a click goes to the tile under it, which opens the details.
import { useEffect } from 'react'
import { createPortal } from 'react-dom'
import { becauseText } from './because'
import type { Item } from './Band'
import './Peek.css'

const WIDTH = 370
/** About as tall as it gets, to keep it on the screen. */
const HEIGHT = 400
const EDGE = 12

const within = (at: number, size: number, room: number) => Math.max(EDGE, Math.min(at - size / 2, room - size - EDGE))

/** "2024 · 2h 15m · Crime, Drama". */
function facts({ year, showcase }: Item): string {
  const minutes = Math.round((showcase?.runtime_s ?? 0) / 60)
  const length = showcase?.seasons ? `${showcase.seasons} season${showcase.seasons === 1 ? '' : 's'}`
    : minutes >= 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : minutes ? `${minutes}m` : undefined
  return [year, length, showcase?.genres.slice(0, 3).join(', ')].filter(Boolean).join(' · ')
}

/** `over` is the tile's place on the screen. `bestOf`: the row in which it is the best rated title. */
export function Peek({ item, over, bestOf, ratings, onGone }: { item: Item; over: DOMRect; bestOf?: string; ratings: boolean; onGone: () => void }) {
  // The tile moves away under it.
  useEffect(() => {
    window.addEventListener('scroll', onGone, { capture: true, passive: true })
    return () => window.removeEventListener('scroll', onGone, { capture: true })
  }, [onGone])
  const { showcase, match } = item
  const rating = ratings ? showcase?.rating : undefined
  const picture = showcase?.backdrop_url ?? showcase?.poster_url ?? item.poster_url
  const text = showcase?.tagline ?? showcase?.overview
  return createPortal(
    <div className="dv-peek-layer" aria-hidden="true">
      <div className="dv-peek" style={{
        width: WIDTH,
        left: within(over.left + over.width / 2, WIDTH, window.innerWidth),
        top: within(over.top + over.height / 2, HEIGHT, window.innerHeight),
      }}>
        <div className="dv-peek-art">
          {picture && <img src={picture} alt="" />}
          {showcase?.logo_url ? <img className="dv-peek-logo" src={showcase.logo_url} alt="" /> : <b>{item.title}</b>}
        </div>
        <div className="dv-peek-body">
          {(rating || bestOf) && (
            <p className="dv-peek-score" data-best={bestOf ? '' : undefined}>
              {rating && <strong>{rating.value.toFixed(1)}</strong>}
              {bestOf && <span>Best of {bestOf}</span>}
              {rating && <span>{rating.votes.toLocaleString('en')} votes</span>}
            </p>
          )}
          {text && <p className="dv-peek-text">{text}</p>}
          <p className="dv-peek-facts">{facts(item)}</p>
          {!!match?.because.length && <p className="dv-peek-facts">{becauseText(match.because)}</p>}
        </div>
      </div>
    </div>,
    document.body,
  )
}
