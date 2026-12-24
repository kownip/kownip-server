import { useMemo, type CSSProperties } from 'react'
import { CONTINUE_ROW } from '../../home/rowOrder'
import { DrawnArt } from '../preview/DrawnArt'
import { PreviewScreen, PreviewStage } from '../preview/PreviewStage'
import { useHomeRowList } from './homeRows'
import './HomePicture.css'

/** How many rows the picture has room for, and how many posters a row has across it. */
const ROWS = 6
const POSTERS = 14

/** A miniature Home for the settings of Layout > Home: the banner, Continue watching and the person's own rows, in their
    order. It draws all the settings as they are now, and lights the part that the setting (`of`) changes. While that part is
    off, the rest is not dimmed. For Continue watching the rows are in the default order: in another one that row can be too
    far down to be in the picture. */
export function HomePicture({ of }: { of: 'banner' | 'continue' | 'order' }) {
  const { all, shown: mine, standard, layout } = useHomeRowList()
  const shown = of === 'continue' ? standard : mine
  const { heroBanner, continueWatching, rowOrder } = layout
  const places = useMemo(() => new Map(shown.map((row, i) => [row.key, i])), [shown])
  const names = shown.slice(0, ROWS).map((row) => row.name).join(', ')
  /** Whether the part that the setting changes is there to be lit. */
  const there = of === 'banner' ? heroBanner : of === 'continue' ? continueWatching : true
  const caption = of === 'banner'
    ? heroBanner ? 'Home with a large featured title above its rows.' : 'Home without a banner: the first row is at the top.'
    : of === 'continue'
      ? continueWatching ? 'Home with the Continue watching row.' : 'Home without the Continue watching row.'
      : `The rows of Home in ${rowOrder === 'custom' ? 'your own' : 'the default'} order: ${names}.`
  return (
    <PreviewStage caption={caption}>
      <PreviewScreen className="hp">
        <div className="hp-banner" data-off={!heroBanner || undefined} data-dim={(there && of !== 'banner') || undefined}>
          <DrawnArt scene={3} />
          <span className="hp-title" /><span className="hp-line" /><span className="hp-play" />
        </div>
        <div className="hp-rows" data-banner={heroBanner || undefined}>
          {/* In the default order in the page, so that a row keeps its element and travels to its new place. */}
          {all.map((row, i) => {
            const place = places.get(row.key)
            const wide = row.key === CONTINUE_ROW
            const lit = of === 'order' || (of === 'continue' && wide)
            return (
              <div key={row.key} className="hp-row" data-off={place === undefined || place >= ROWS || undefined} data-dim={(there && !lit) || undefined} data-lit={(of === 'continue' && wide) || undefined} style={{ '--at': Math.min(place ?? 0, ROWS) } as CSSProperties}>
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
