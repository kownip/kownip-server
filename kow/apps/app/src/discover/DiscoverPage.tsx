// `#/discover`: a row of titles for each thing the person likes to watch, then what is popular on streaming services. moss makes the
// rows (GET /api/v1/discover). A title in a library opens its page; any other opens its request card.
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { DiscoverIcon, EmptyState, ErrorPanel, PosterStrip, searchHitPath, useAcquisition, type DiscoverAnswer, type PosterItem } from '@kow/shared'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { discoverQuery, waiting } from '../queries/discover'
import { RequestCard } from '../search/RequestCard'
import { useMarkRequested } from '../search/requests'
import { Frame } from '../search/SearchPages'
import { becauseText } from './because'
import './DiscoverPage.css'

type Row = DiscoverAnswer['rows'][number]
type Item = Row['items'][number]

/** `requested`: somebody asked for the title. Most titles here are in no library, so a card says only what differs from that. */
function card(hit: Item, requested: boolean, onOpen: (hit: Item) => void): PosterItem {
  const base = { id: `${hit.kind}:${hit.id}`, title: hit.title, posterUrl: hit.poster_url }
  if (hit.discovery) return { ...base, detail: requested ? hit.subtitle : hit.year ? String(hit.year) : '', onOpen: () => onOpen(hit) }
  const facts = { ...hit.badges, content_rating: hit.content_rating }
  return {
    ...base, detail: [hit.year, 'In library'].filter(Boolean).join(' · '), href: searchHitPath(hit),
    ...(hit.badges ? { badges: <PosterBadges facts={facts} />, badgeNames: <BadgeNames facts={facts} /> } : {}),
  }
}

function DiscoverRow({ row, onOpen }: { row: Row; onOpen: (hit: Item) => void }) {
  const hits = useMarkRequested(row.items)
  return (
    <section className="dv-row" aria-labelledby={`dv-${row.id}`}>
      <div className="dv-head">
        <h2 id={`dv-${row.id}`}>{row.title}</h2>
        {row.because.length > 0 && <p>{becauseText(row.because)}</p>}
      </div>
      <PosterStrip label={row.title} items={hits.map((hit, i) => card(hit, hit !== row.items[i], onOpen))} />
    </section>
  )
}

export function DiscoverPage() {
  const page = useQuery(discoverQuery())
  const acquisition = useAcquisition()
  const [open, setOpen] = useState<Item | null>(null)
  const rows = page.data?.rows ?? []
  const services = rows.some((row) => row.kind === 'service')
  return (
    <Frame title="Discover">
      <div className="dv sr-wide">
        {page.isError && !page.data && <ErrorPanel error={page.error} title="Couldn't load Discover" onRetry={() => void page.refetch()} />}
        {(page.isPending || waiting(page.data)) && <p className="sr-hint" role="status">Looking for titles you may like…</p>}
        {page.data?.status === 'failed' && rows.length === 0 && (
          <EmptyState icon={<DiscoverIcon />}>kownip could not make your suggestions. Open this page again in a few minutes.</EmptyState>
        )}
        {page.data?.status === 'ready' && rows.length === 0 && (
          <EmptyState icon={<DiscoverIcon />}>
            {acquisition ? 'Watch a few films or series, and titles like them show here.' : 'Watch a few films or series, and titles like them from your libraries show here.'}
          </EmptyState>
        )}
        {rows.map((row) => <DiscoverRow key={row.id} row={row} onOpen={setOpen} />)}
        {services && <p className="sr-hint">Popularity from TMDB. What each service has comes from JustWatch.</p>}
      </div>
      {open && <RequestCard key={open.id} hit={open} match={open.match} onClose={() => setOpen(null)} />}
    </Frame>
  )
}
