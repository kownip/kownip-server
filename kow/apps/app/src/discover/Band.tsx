// The rows of Discover in each view: a band of staggered tiles (tiling.ts), or a line that scrolls sideways.
import { Link } from 'react-router'
import { ChevronIcon } from '@kow/shared'
import { becauseText } from './because'
import { SideScroll } from '../SideScroll'
import { TitleTile, useTiles, type Item, type Row } from './Tile'
import { bandFor, placed, seedOf, sizeFor, type Tile } from './tiling'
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

/** `seed` decides the pattern: another one each time moss makes the page again. */
export function Band({ row, more, width, seed, onOpen }: { row: Row; more?: string; width: number; seed: string; onOpen: (item: Item) => void }) {
  const number = seedOf(`${row.id} ${seed}`)
  const band = bandFor(row.items.length, sizeFor(width), number)
  const items = placed(row.items, row.best, band.tiles, number)
  const { corner, requested } = useTiles(row.items)
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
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
export function Shelf({ row, more, onOpen }: { row: Row; more?: string; onOpen: (item: Item) => void }) {
  const { corner, requested } = useTiles(row.items)
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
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

/** The place of a band while its titles are on their way. */
export function BandSkeleton({ width }: { width: number }) {
  const band = bandFor(20, sizeFor(width), 1)
  return (
    <ul className="dv-band" aria-hidden="true" style={{ aspectRatio: `${band.width} / ${band.height}` }}>
      {band.tiles.map((tile) => <li key={tile.join()} style={place(tile, band.width, band.height)}><span className="dv-tile dv-wait" /></li>)}
    </ul>
  )
}
