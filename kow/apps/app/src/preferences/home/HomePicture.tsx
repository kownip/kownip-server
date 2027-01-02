import { useMemo, type CSSProperties } from 'react'
import { CONTINUE_ROW } from '../../home/rowOrder'
import { DrawnArt } from '../preview/DrawnArt'
import { PreviewScreen, PreviewStage } from '../preview/PreviewStage'
import { useHomeRowList } from './homeRows'
import './HomePicture.css'

/** How many rows the picture has room for, and how many posters a row has across it. */
const ROWS = 6
const POSTERS = 14

/** A miniature Home for the settings of Layout > Home: the banner and the rows that are on, in the person's order. It draws both
    settings as they are now, and lights the part that the setting (`of`) changes. While the banner is off, its picture does not
    dim the rest. */
export function HomePicture({ of }: { of: 'banner' | 'rows' }) {
  const { all, rows, heroBanner } = useHomeRowList()
  const places = useMemo(() => new Map(rows.filter((row) => row.on).map((row, i) => [row.key, i])), [rows])
  const names = rows.filter((row) => row.on).slice(0, ROWS).map((row) => row.name).join(', ')
  const caption = of === 'rows'
    ? names ? `The rows of Home: ${names}.` : 'Home with no rows.'
    : heroBanner ? 'Home with a large featured title above its rows.' : 'Home without a banner: the first row is at the top.'
  return (
    <PreviewStage caption={caption}>
      <PreviewScreen className="hp">
        <div className="hp-banner" data-off={!heroBanner || undefined} data-dim={of === 'rows' || undefined}>
          <DrawnArt scene={3} />
          <span className="hp-title" /><span className="hp-line" /><span className="hp-play" />
        </div>
        <div className="hp-rows" data-banner={heroBanner || undefined}>
          {/* In the default order in the page, so that a row keeps its element and travels to its new place. */}
          {all.map((row, i) => {
            const place = places.get(row.key)
            const wide = row.key === CONTINUE_ROW
            return (
              <div key={row.key} className="hp-row" data-off={place === undefined || place >= ROWS || undefined} data-dim={(of === 'banner' && heroBanner) || undefined} style={{ '--at': Math.min(place ?? 0, ROWS) } as CSSProperties}>
                <span className="hp-name">{row.name}</span>
                <span className="hp-posters">
                  {Array.from({ length: wide ? POSTERS / 2 : POSTERS }, (_, n) => (
                    <span key={n} className={wide ? 'hp-poster hp-poster--wide' : 'hp-poster'}>
                      <DrawnArt scene={i + n} />
                      {wide && <i style={{ width: `${70 - n * 13}%` }} />}
                    </span>
                  ))}
                </span>
              </div>
            )
          })}
        </div>
        <div className="hp-bar" />
      </PreviewScreen>
    </PreviewStage>
  )
}
