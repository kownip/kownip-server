// One title of Discover, in every view of the page. A wide tile has the title's wide picture with its logo, a tall one its poster.
// The best rated title of a row has a golden shimmer around it: something to find.
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { type DiscoverAnswer } from '@kow/shared'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { useBadgeSettings } from '../badges/settings'
import { useMarkRequested } from '../search/requests'
import './Tile.css'

export type Row = DiscoverAnswer['rows'][number]
export type Item = Row['items'][number]

/** Marks an element with `data-live` while it is on the screen: what moves in it stands still elsewhere. */
export function useLive<E extends HTMLElement>(): RefObject<E | null> {
  const box = useRef<E>(null)
  useEffect(() => {
    const el = box.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(([entry]) => el.toggleAttribute('data-live', entry!.isIntersecting))
    observer.observe(el)
    return () => observer.disconnect()
  }, [])
  return box
}

/** The light around the best title. */
function Shimmer() {
  const box = useLive<HTMLSpanElement>()
  return <span className="dv-gem" ref={box} aria-hidden="true"><i /><i /></span>
}

/** A picture over its skeleton. One that arrives fades in, and the skeleton fades out under it; one from the cache is there at once. */
function Picture({ url, onError }: { url: string; onError: () => void }) {
  const image = useRef<HTMLImageElement>(null)
  const [status, setStatus] = useState<'loaded' | 'shown'>()
  useLayoutEffect(() => {
    if (image.current?.complete && image.current.naturalWidth > 0) setStatus('shown')
  }, [])
  return (
    <>
      {status !== 'shown' && <span className="sk dv-pic-wait" />}
      <img ref={image} className="dv-pic" src={url} alt="" loading="lazy" decoding="async" data-ready={status}
        onLoad={() => setStatus((now) => now ?? 'loaded')} onAnimationEnd={() => setStatus('shown')} onError={onError} />
    </>
  )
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
    <span className="dv-art" data-material="tile">
      {picture && <Picture key={picture} url={picture} onError={fail(picture)} />}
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

/** What the tiles of a list share: who asked for a title already, and the corner of the badges. */
export function useTiles(items: Item[]): { corner: string; requested: ReadonlySet<string> } {
  const hits = useMarkRequested(items)
  const { settings } = useBadgeSettings()
  return { corner: settings.corner, requested: new Set(hits.filter((hit, i) => hit !== items[i]).map((hit) => hit.id)) }
}

/** What a list item holds for one title. `bestOf`: the row in which it is the best rated. `large` says what led to it. */
export function TitleTile({ item, wide, large, bestOf, requested, onOpen }: {
  item: Item; wide: boolean; large?: boolean; bestOf?: string; requested: boolean; onOpen: (item: Item) => void
}) {
  const state = requested ? 'Requested' : item.discovery ? undefined : 'In Library'
  const like = large && item.match?.because[0]
  return (
    <>
      {bestOf && <Shimmer />}
      <button
        type="button" className="dv-tile" data-press="parent" data-place={item.id}
        onClick={() => onOpen(item)}
      >
        <TileArt item={item} wide={wide} tag={state ?? (like ? `Like ${like}` : undefined)} />
        <span className="pb-names">
          {[item.title, item.year, state, bestOf && `best rated of ${bestOf}`].filter(Boolean).join(', ')}{' '}
          <BadgeNames facts={factsOf(item)} place="discover" />
        </span>
      </button>
    </>
  )
}
