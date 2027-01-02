// The rows of Discover in each view: a band of staggered tiles (tiling.ts), or a line that scrolls sideways.
import { Link } from 'react-router'
import { ChevronIcon, SkeletonBar } from '@kow/shared'
import { becauseText } from './because'
import { SideScroll } from '../SideScroll'
import { TitleTile, useLive, useTiles, type Item, type Row } from './Tile'
import { bandFor, placed, seedOf, sizeFor, type Tile } from './tiling'
import type { View } from './topics'
import { useArrival } from './useArrival'
import './Band.css'

const place = ([x, y, w, h]: Tile, width: number, height: number) =>
  ({ left: `${(x / width) * 100}%`, top: `${(y / height) * 100}%`, width: `${(w / width) * 100}%`, height: `${(h / height) * 100}%` })

/** `more`: the query of the page with more of the row, which its name opens. */
function RowHead({ row, more }: { row: Row; more: string | undefined }) {
  return (
    <div className="dv-head">
      <h2 id={`dv-${row.id}`}>{more ? <Link to={{ search: more }} state={{ fromTop: true }}><span>{row.title}</span><ChevronIcon /></Link> : row.title}</h2>
      {row.because.length > 0 && <p>{becauseText(row.because)}</p>}
    </div>
  )
}

/** `page` names the page that it is on, whose rows fly in once. `seed` decides the pattern: another one each time moss makes the page again. */
export function Band({ row, page, more, width, seed, onOpen }: { row: Row; page: string; more?: string; width: number; seed: string; onOpen: (item: Item) => void }) {
  const number = seedOf(`${row.id} ${seed}`)
  const band = bandFor(row.items.length, sizeFor(width), number)
  const items = placed(row.items, row.best, band.tiles, number)
  const { corner, requested } = useTiles(row.items)
  const live = useLive<HTMLElement>()
  useArrival(live, page, row.id)
  return (
    <section className="dv-row" ref={live} aria-labelledby={`dv-${row.id}`}>
      <RowHead row={row} more={more} />
      <ul className="dv-band" data-corner={corner} style={{ aspectRatio: `${band.width} / ${band.height}` }}>
        {items.map((item, i) => {
          const tile = band.tiles[i]!
          return (
            <li key={item.id} style={place(tile, band.width, band.height)} data-best={item.id === row.best ? '' : undefined}>
              <TitleTile item={item} wide={tile[2] > tile[3]} large={i === 0} bestOf={item.id === row.best ? row.title : undefined}
                requested={requested.has(item.id)} onOpen={onOpen} />
            </li>
          )
        })}
      </ul>
    </section>
  )
}

/** A row as one line of wide pictures. */
export function Shelf({ row, page, more, onOpen }: { row: Row; page: string; more?: string; onOpen: (item: Item) => void }) {
  const { corner, requested } = useTiles(row.items)
  const live = useLive<HTMLElement>()
  useArrival(live, page, row.id)
  return (
    <section className="dv-row" ref={live} aria-labelledby={`dv-${row.id}`}>
      <RowHead row={row} more={more} />
      <SideScroll name={row.title} className="dv-shelf" data-corner={corner}>
        {row.items.map((item) => (
          <li key={item.id} data-best={item.id === row.best ? '' : undefined}>
            <TitleTile item={item} wide bestOf={item.id === row.best ? row.title : undefined} requested={requested.has(item.id)} onOpen={onOpen} />
          </li>
        ))}
      </SideScroll>
    </section>
  )
}

const WAITING_ROWS = [1, 2]
const WAITING_TILES = Array.from({ length: 8 }, (_, i) => i)

/** The places of the first rows while their titles are on their way. */
export function RowsSkeleton({ view, width }: { view: View; width: number }) {
  return WAITING_ROWS.map((row) => {
    const band = bandFor(20, sizeFor(width), row)
    return (
      <div className="dv-row" key={row} aria-hidden="true">
        <div className="dv-head"><SkeletonBar width={200} className="dv-head-wait" /></div>
        {view === 'shelves'
          ? <ul className="dv-shelf dv-shelf-wait">{WAITING_TILES.map((i) => <li key={i}><span className="dv-tile sk" /></li>)}</ul>
          : (
            <ul className="dv-band" style={{ aspectRatio: `${band.width} / ${band.height}` }}>
              {band.tiles.map((tile) => <li key={tile.join()} style={place(tile, band.width, band.height)}><span className="dv-tile sk" /></li>)}
            </ul>
          )}
      </div>
    )
  })
}
