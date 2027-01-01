// `#/discover`: a band of titles for each thing the person likes to watch, then what is popular on streaming services. A topic
// (`?type=series&language=fr`) has a band for each of its genres instead. moss makes the rows (GET /api/v1/discover). A tile
// opens the title's details over the page, so that closing them leads back to the same place.
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useSearchParams } from 'react-router'
import { Chips, ChevronIcon, DiscoverIcon, EmptyState, ErrorPanel, Menu, PinIcon, tabPanelId, useAcquisition, ViewSwitch, type DiscoverAnswer, type DiscoverTopic, type MenuEntry } from '@kow/shared'
import { discoverQuery, waiting } from '../queries/discover'
import { RequestCard } from '../search/RequestCard'
import { Frame } from '../search/SearchPages'
import { Band, BandSkeleton, Shelf, Wall } from './Band'
import type { Item } from './Tile'
import { MAX_PINS, TYPES, VIEWS, parseTopic, topicKey, topicName } from './topics'
import { useChoices } from './useChoices'
import { useWidth } from './useWidth'
import './DiscoverPage.css'

/** From this width of the page on, two bands stand beside each other: on an ultrawide window, where every page is zoomed. */
const TWO_COLUMNS = 1560
const COLUMN_GAP = 28
const FOR_YOU = 'for-you'

/** One choice of a topic as a button with a menu: what is chosen, or that all are. */
function Choice({ label, all, chosen, options, onChoose }: {
  label: string; all: string; chosen: string | undefined; options: { id: string; name: string }[]; onChoose: (id: string | undefined) => void
}) {
  const items: MenuEntry[] = [
    { label: all, checked: !chosen, onSelect: () => onChoose(undefined) },
    'separator',
    ...options.map(({ id, name }) => ({ label: name, key: id, checked: id === chosen, onSelect: () => onChoose(id) })),
  ]
  const name = options.find((option) => option.id === chosen)?.name ?? chosen ?? all
  return <Menu label={label} alignStart selection="single" items={items} triggerClassName="btn" triggerLabel={`${label}: ${name}`}>{name}<ChevronIcon /></Menu>
}

function Filters({ topic, page, onChange }: { topic: DiscoverTopic; page: DiscoverAnswer | undefined; onChange: (topic: DiscoverTopic) => void }) {
  const { pins, known, toggle } = useChoices()
  const pinned = pins.some((pin) => topicKey(pin) === topicKey(topic))
  const languages = page?.languages ?? []
  const genres = (page?.rows ?? []).map((row) => ({ id: row.title, name: row.title }))
  return (
    <div className="dv-filters">
      {languages.length > 0 && (
        <Choice label="Language" all="Any Language" chosen={topic.language} options={languages.map(({ code, name }) => ({ id: code, name }))}
          onChoose={(language) => onChange({ ...topic, language })} />
      )}
      <Choice label="Years" all="Any Year" chosen={topic.era} options={page?.eras ?? []} onChoose={(era) => onChange({ ...topic, era: era as DiscoverTopic['era'] })} />
      <Choice label="Genre" all="All Genres" chosen={topic.genre} options={genres} onChoose={(genre) => onChange({ ...topic, genre })} />
      <button type="button" className="btn" aria-pressed={pinned} disabled={!known || (!pinned && pins.length >= MAX_PINS)} onClick={() => toggle(topic)}>
        <PinIcon />{pinned ? 'Pinned' : 'Pin'}
      </button>
    </div>
  )
}

export function DiscoverPage() {
  const [params, setParams] = useSearchParams()
  const topic = parseTopic(Object.fromEntries(params))
  const page = useQuery(discoverQuery(topic))
  const acquisition = useAcquisition()
  const { pins, view, show: showView } = useChoices()
  const [open, setOpen] = useState<Item | null>(null)
  const [box, width] = useWidth(1200)

  const show = (next: DiscoverTopic | undefined) => setParams(Object.fromEntries(Object.entries(next ?? {}).filter(([, value]) => value)))
  const tabs = [
    { id: FOR_YOU, label: 'For You', topic: undefined },
    ...pins.map((pin) => ({ id: topicKey(pin), label: topicName(pin), topic: pin })),
    ...TYPES.map(({ type, name }) => ({ id: type, label: name, topic: { type } })),
  ]
  const pin = topic && pins.find((one) => topicKey(one) === topicKey(topic))
  const tab = pin ? topicKey(pin) : topic?.type ?? FOR_YOU

  const columns = width >= TWO_COLUMNS ? 2 : 1
  const bandWidth = (width - (columns - 1) * COLUMN_GAP) / columns
  const all = page.data?.rows ?? []
  // The chosen genre is first, and the others stay under it.
  const rows = [...all.filter((row) => row.title === topic?.genre), ...all.filter((row) => row.title !== topic?.genre)]
  // A wall has no names to tell the genres apart, so there the others go.
  const onWall = topic?.genre ? rows.filter((row) => row.title === topic.genre) : rows
  const services = rows.some((row) => row.kind === 'service')
  const loading = page.isPending || waiting(page.data)
  return (
    <Frame title="Discover" tools={<ViewSwitch label="View" views={VIEWS} value={view} onChange={showView} />}>
      <div className="dv sr-wide" ref={box}>
        <Chips label="Discover" tabs={tabs} value={tab} onChange={(id) => show(tabs.find((one) => one.id === id)?.topic)} />
        {topic && <Filters topic={topic} page={page.data} onChange={show} />}
        <div className="dv" role="tabpanel" id={tabPanelId(tab)} aria-labelledby={`tab-${tab}`}>
          {page.isError && !page.data && <ErrorPanel error={page.error} title="Couldn't load Discover" onRetry={() => void page.refetch()} />}
          {loading && <p className="sr-hint" role="status">{topic ? `Looking for ${topicName({ ...topic, genre: undefined })}…` : 'Looking for titles you may like…'}</p>}
          {loading && <BandSkeleton width={bandWidth} />}
          {page.data?.status === 'failed' && rows.length === 0 && (
            <EmptyState icon={<DiscoverIcon />}>kownip could not make your suggestions. Open this page again in a few minutes.</EmptyState>
          )}
          {page.data?.status === 'ready' && rows.length === 0 && (
            <EmptyState icon={<DiscoverIcon />}>
              {topic ? 'There are not enough titles of this kind. Choose another language or other years.'
                : acquisition ? 'Watch a few films or series, and titles like them show here.' : 'Watch a few films or series, and titles like them from your libraries show here.'}
            </EmptyState>
          )}
          {rows.length > 0 && view === 'wall' && <Wall rows={onWall.length > 0 ? onWall : rows} seed={page.data?.built_at ?? ''} onOpen={setOpen} />}
          {rows.length > 0 && view === 'shelves' && <div className="dv-rows">{rows.map((row) => <Shelf key={row.id} row={row} onOpen={setOpen} />)}</div>}
          {rows.length > 0 && view === 'bands' && (
            <div className="dv-rows" data-columns={columns}>
              {rows.map((row) => <Band key={row.id} row={row} width={bandWidth} seed={page.data?.built_at ?? ''} onOpen={setOpen} />)}
            </div>
          )}
          {services && <p className="sr-hint">Popularity from TMDB. What each service has comes from JustWatch.</p>}
        </div>
      </div>
      {open && <RequestCard key={open.id} hit={open} match={open.match} libraryItem={!open.discovery} onClose={() => setOpen(null)} />}
    </Frame>
  )
}
