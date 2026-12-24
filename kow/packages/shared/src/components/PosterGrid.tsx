import { useState, type ReactNode } from 'react'
import { Link } from 'react-router'
import { getConfig } from '../config'
import { PosterArt } from './PosterArt'
import './PosterGrid.css'

export interface PosterItem {
  id: string
  title: string
  /** One quiet line under the title: year, runtime, rating. */
  detail?: string
  /** A path on moss, as moss reports it. */
  posterUrl?: string
  /** A short marker on the poster, e.g. when the item cannot play yet. */
  flag?: string
  /** Drawn on the poster over the picture: badges. Hide them from screen readers, and say them in `badgeNames`. */
  badges?: ReactNode
  /** What `badges` say, for a screen reader. It is read after the title and the detail. */
  badgeNames?: ReactNode
  /** An in-app path the card opens. Without one, the card is not a link. */
  href?: string
  /** Router state handed to the page the card opens. */
  state?: unknown
  /** Without `href`: the card is a button that calls this (for example to open a dialog). */
  onOpen?: () => void
}

/** A poster, or the title's first letter when there is none or it fails to load: moss serves art only after a
    metadata fetch, so a library often starts with none. */
export function Poster({ item }: { item: Pick<PosterItem, 'title' | 'posterUrl' | 'flag' | 'badges'> }) {
  const [failed, setFailed] = useState(false)
  // A provider poster (a discovery title) is a full URL; a moss path gets the API base.
  const src = item.posterUrl && !failed
    ? /^https?:\/\//.test(item.posterUrl) ? item.posterUrl : `${getConfig().apiBase}${item.posterUrl}`
    : undefined
  return (
    <PosterArt className="poster">
      {src ? (
        <img src={src} alt="" loading="lazy" decoding="async" onError={() => setFailed(true)} />
      ) : (
        <span className="poster-blank" aria-hidden="true">{item.title.trim().charAt(0).toUpperCase()}</span>
      )}
      {item.flag && <span className="poster-flag">{item.flag}</span>}
      {item.badges}
    </PosterArt>
  )
}

/** Items as a wall of posters, in the order given. The grid fills the page's width; a phone shows two across.
    A card with an `href` is a link to it; a card with `onOpen` is a button. */
export function PosterGrid({ items, label, action }: { items: PosterItem[]; label: string; action?: (item: PosterItem) => ReactNode }) {
  return (
    <ul className="poster-grid" aria-label={label}>
      {items.map((item) => {
        const body = (
          <>
            <Poster item={item} />
            <span className="poster-title" title={item.title}>{item.title}</span>
            {item.detail && <span className="poster-detail" title={item.detail}>{item.detail}</span>}
            {item.badgeNames}
          </>
        )
        return (
          <li key={item.id} className="poster-card">
            {item.href ? <Link to={item.href} state={item.state} className="poster-link">{body}</Link>
              : item.onOpen ? <button type="button" className="poster-link" onClick={item.onOpen}>{body}</button> : body}
            {action?.(item)}
          </li>
        )
      })}
    </ul>
  )
}

/** One row of posters that scrolls sideways, for a preview of what a library holds: the same cell as the grid,
    at a fixed width. `end` is a last cell after the posters (a link to the rest). The browser's own scrolling and
    overscroll do the work; the CSS keeps a swipe against an end from turning into back or forward. */
export function PosterStrip({ items, label, end, focusable = false }: { items: PosterItem[]; label: string; end?: ReactNode; focusable?: boolean }) {
  return (
    <ul className="poster-strip" aria-label={label}>
      {items.map((item) => {
        const body = (
          <>
            <Poster item={item} />
            <span className="poster-title" title={item.title}>{item.title}</span>
            {item.detail && <span className="poster-detail" title={item.detail}>{item.detail}</span>}
            {item.badgeNames}
          </>
        )
        if (item.href) return <li key={item.id} className="poster-card"><Link to={item.href} state={item.state} className="poster-link">{body}</Link></li>
        if (item.onOpen) return <li key={item.id} className="poster-card"><button type="button" className="poster-link" aria-haspopup="dialog" onClick={item.onOpen}>{body}</button></li>
        return (
          // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- a card without a page is still reachable by keyboard
          <li key={item.id} className="poster-card" tabIndex={focusable ? 0 : undefined} aria-label={focusable ? item.title : undefined}>{body}</li>
        )
      })}
      {end && <li className="poster-card poster-end">{end}</li>}
    </ul>
  )
}
