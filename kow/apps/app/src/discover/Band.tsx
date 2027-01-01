// The rows of Discover in each view: a band of staggered tiles (tiling.ts), a line that scrolls sideways, and all rows mixed on a wall.
import { becauseText } from './because'
import { TitleTile, useTiles, type Item, type Row } from './Tile'
import { bandFor, mixed, placed, seedOf, sizeFor, type Tile } from './tiling'
import './Band.css'

const place = ([x, y, w, h]: Tile, width: number, height: number) =>
  ({ left: `${(x / width) * 100}%`, top: `${(y / height) * 100}%`, width: `${(w / width) * 100}%`, height: `${(h / height) * 100}%` })

function RowHead({ row }: { row: Row }) {
  return (
    <div className="dv-head">
      <h2 id={`dv-${row.id}`}>{row.title}</h2>
      {row.because.length > 0 && <p>{becauseText(row.because)}</p>}
    </div>
  )
}

/** `seed` decides the pattern: another one each time moss makes the page again. */
export function Band({ row, width, seed, onOpen }: { row: Row; width: number; seed: string; onOpen: (item: Item) => void }) {
  const number = seedOf(`${row.id} ${seed}`)
  const band = bandFor(row.items.length, sizeFor(width), number)
  const items = placed(row.items, row.best, band.tiles, number)
  const { corner, requested } = useTiles(row.items)
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
      <RowHead row={row} />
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
export function Shelf({ row, onOpen }: { row: Row; onOpen: (item: Item) => void }) {
  const { corner, requested } = useTiles(row.items)
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
      <RowHead row={row} />
      <ul className="dv-shelf" data-corner={corner}>
        {row.items.map((item) => (
          <li key={item.id} data-best={item.id === row.best ? '' : undefined}>
            <TitleTile item={item} wide bestOf={item.id === row.best ? row.title : undefined} requested={requested.has(item.id)} onOpen={onOpen} />
          </li>
        ))}
      </ul>
    </section>
  )
}

/** The titles of all rows, mixed and each one once. */
export function Wall({ rows, seed, onOpen }: { rows: Row[]; seed: string; onOpen: (item: Item) => void }) {
  const titles = mixed(rows, seedOf(seed))
  const { corner, requested } = useTiles(titles.map(({ item }) => item))
  return (
    <>
      <ul className="dv-wall" data-corner={corner} aria-label="Titles">
        {titles.map(({ item, bestOf, large }) => (
          <li key={item.id} data-best={bestOf ? '' : undefined} data-large={large ? '' : undefined}>
            <TitleTile item={item} wide={false} large={large} bestOf={bestOf} requested={requested.has(item.id)} onOpen={onOpen} />
          </li>
        ))}
      </ul>
    </>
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
