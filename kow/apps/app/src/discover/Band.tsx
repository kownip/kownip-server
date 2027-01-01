// One row of Discover as a band of staggered tiles (tiling.ts). A wide tile has the title's wide picture with its logo, a tall one
// its poster. The best rated title of the row has a golden shimmer around it: something to find.
import { useEffect, useRef, useState } from 'react'
import { useDebounced, type DiscoverAnswer } from '@kow/shared'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { useBadgeSettings } from '../badges/settings'
import { ratingShows } from '../badges/model'
import { useMarkRequested } from '../search/requests'
import { becauseText } from './because'
import { Peek } from './Peek'
import { bandFor, placed, seedOf, sizeFor, type Tile } from './tiling'
import './Band.css'

export type Row = DiscoverAnswer['rows'][number]
export type Item = Row['items'][number]

/** How long a mouse rests on a tile before its card shows (ms). */
const REST = 320

const place = ([x, y, w, h]: Tile, width: number, height: number) =>
  ({ left: `${(x / width) * 100}%`, top: `${(y / height) * 100}%`, width: `${(w / width) * 100}%`, height: `${(h / height) * 100}%` })

/** The light around the best title moves only while it is on the screen. */
function Shimmer() {
  const box = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    const el = box.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(([entry]) => el.toggleAttribute('data-live', entry!.isIntersecting))
    observer.observe(el)
    return () => observer.disconnect()
  }, [])
  return <span className="dv-gem" ref={box} aria-hidden="true"><i /><i /></span>
}

function TileArt({ item, wide, tag }: { item: Item; wide: boolean; tag?: string }) {
  const [broken, setBroken] = useState<string[]>([])
  const { showcase } = item
  const poster = showcase?.poster_url ?? item.poster_url
  const choices = wide ? [showcase?.backdrop_url, poster] : [poster, showcase?.backdrop_url]
  const picture = choices.find((url) => url && !broken.includes(url))
  const logo = showcase?.logo_url && !broken.includes(showcase.logo_url) ? showcase.logo_url : undefined
  const fail = (url: string) => () => setBroken((known) => [...known, url])
  // A poster has the title in it.
  const named = wide || picture !== poster
  return (
    <span className="dv-art">
      {picture && <img className="dv-pic" src={picture} alt="" loading="lazy" decoding="async" onError={fail(picture)} />}
      {named && (
        <span className="dv-name">
          {logo ? <img src={logo} alt="" loading="lazy" decoding="async" onError={fail(logo)} /> : <b>{item.title}</b>}
        </span>
      )}
      <PosterBadges facts={factsOf(item)} place="discover" />
      {tag && <span className="dv-tag">{tag}</span>}
    </span>
  )
}

const factsOf = (item: Item) => ({ ...item.badges, content_rating: item.content_rating, rating: item.showcase?.rating ?? item.badges?.rating })

/** `seed` decides the pattern: another one each time moss makes the page again. */
export function Band({ row, width, seed, onOpen }: { row: Row; width: number; seed: string; onOpen: (item: Item) => void }) {
  const hits = useMarkRequested(row.items)
  const { settings } = useBadgeSettings()
  const [hovered, setHovered] = useState<{ item: Item; over: DOMRect } | null>(null)
  const rested = useDebounced(hovered, REST)
  const number = seedOf(`${row.id} ${seed}`)
  const band = bandFor(row.items.length, sizeFor(width), number)
  const items = placed(row.items, row.best, band.tiles, number)
  const requested = new Set(hits.filter((hit, i) => hit !== row.items[i]).map((hit) => hit.id))
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
      <div className="dv-head">
        <h2 id={`dv-${row.id}`}>{row.title}</h2>
        {row.because.length > 0 && <p>{becauseText(row.because)}</p>}
      </div>
      <ul className="dv-band" data-corner={settings.corner} style={{ aspectRatio: `${band.width} / ${band.height}` }}>
        {items.map((item, i) => {
          const tile = band.tiles[i]!
          const state = requested.has(item.id) ? 'Requested' : item.discovery ? undefined : 'In Library'
          const like = i === 0 && item.match?.because[0]
          const best = item.id === row.best
          return (
            <li key={item.id} style={place(tile, band.width, band.height)} data-best={best ? '' : undefined}>
              {best && <Shimmer />}
              <button
                type="button" className="dv-tile"
                onClick={() => { setHovered(null); onOpen(item) }}
                onPointerEnter={(event) => { if (event.pointerType === 'mouse') setHovered({ item, over: event.currentTarget.getBoundingClientRect() }) }}
                onPointerLeave={() => setHovered(null)}
              >
                <TileArt item={item} wide={tile[2] > tile[3]} tag={state ?? (like ? `Like ${like}` : undefined)} />
                <span className="pb-names">
                  {[item.title, item.year, state, best && `best rated of ${row.title}`].filter(Boolean).join(', ')}{' '}
                  <BadgeNames facts={factsOf(item)} place="discover" />
                </span>
              </button>
            </li>
          )
        })}
      </ul>
      {hovered && rested === hovered && (
        <Peek item={hovered.item} over={hovered.over} bestOf={hovered.item.id === row.best ? row.title : undefined}
          ratings={settings.enabled && ratingShows(settings, 'discover')} onGone={() => setHovered(null)} />
      )}
    </section>
  )
}

/** The place of a band while its titles are on their way. */
export function BandSkeleton({ width }: { width: number }) {
  const band = bandFor(20, sizeFor(width), 1)
  return (
    <ul className="dv-band" aria-hidden="true" style={{ aspectRatio: `${band.width} / ${band.height}` }}>
      {band.tiles.map((tile) => <li key={tile.join()} style={place(tile, band.width, band.height)}><span className="dv-tile dv-wait" /></li>)}
    </ul>
  )
}
