// The genres of Discover's Movies and Shows, all in view: one row that scrolls sideways on a phone, and lines on a wider window. Each is
// a link to its page, so Back leads to the genre before.
import { useLayoutEffect, useRef } from 'react'
import { Link } from 'react-router'
import type { DiscoverAnswer, DiscoverTopic } from '@kow/shared'
import { outerGenre, topicSearch, withGenre } from './topics'

export function Genres({ topic, genres }: { topic: DiscoverTopic; genres: DiscoverAnswer['genres'] }) {
  const row = useRef<HTMLElement>(null)
  const chosen = outerGenre(topic.genre)
  const loaded = genres.length > 0
  // Keep the chosen one in view, also when the window gets narrower, without moving the page.
  useLayoutEffect(() => {
    const el = row.current
    const chip = el?.querySelector<HTMLElement>('[aria-current]')
    if (!el || !chip) return
    const show = () => {
      const side = parseFloat(getComputedStyle(el).paddingLeft) || 0
      if (chip.offsetLeft - side < el.scrollLeft) el.scrollLeft = chip.offsetLeft - side
      else if (chip.offsetLeft + chip.offsetWidth + side > el.scrollLeft + el.clientWidth) el.scrollLeft = chip.offsetLeft + chip.offsetWidth + side - el.clientWidth
    }
    show()
    if (typeof ResizeObserver === 'undefined') return
    const size = new ResizeObserver(show)
    size.observe(el)
    return () => size.disconnect()
  }, [chosen, loaded])
  const chips: { id: string | undefined; name: string }[] = loaded ? [{ id: undefined, name: 'All' }, ...genres] : []
  return (
    <nav className="kow-chips dv-genres" aria-label="Genres" ref={row}>
      {chips.map(({ id, name }) => (
        <Link key={id ?? 'all'} className="kow-chip" data-material="control" to={{ search: topicSearch(withGenre(topic, id)) }}
          aria-current={id === chosen ? (id === topic.genre ? 'page' : 'true') : undefined}>
          {name}
        </Link>
      ))}
    </nav>
  )
}
