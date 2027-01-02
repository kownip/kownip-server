// `#/discover`: a band of titles for each thing the person likes to watch, then what is popular on streaming services. Movies and
// Shows (`?type=shows`) have a band for each genre, and a genre (`&genre=noir`) only its own titles, also of one studio or one season. moss makes the rows
// (GET /api/v1/discover). A tile opens the title's details over the page, so that closing them leads back to the same place.
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useSearchParams } from 'react-router'
import { Chips, ChevronIcon, DiscoverIcon, EmptyState, ErrorPanel, Menu, PinIcon, tabPanelId, useAcquisition, ViewSwitch, type DiscoverAnswer, type DiscoverTopic, type MenuEntry } from '@kow/shared'
import { discoverQuery, useGenres, useStudios, waiting } from '../queries/discover'
import { RequestCard } from '../search/RequestCard'
import { Frame } from '../search/SearchPages'
import { Band, RowsSkeleton, Shelf } from './Band'
import { DaysDialog } from './DaysDialog'
import type { Item, Row } from './Tile'
import { MAX_PINS, RATINGS, TYPES, VIEWS, daysOf, eraName, genreName, isNarrow, languageName, outerGenre, parseTopic, studioName, topicKey, topicName, topicSearch, withGenre } from './topics'
import { useChoices } from './useChoices'
import { useWidth } from './useWidth'
import './DiscoverPage.css'

/** From this width of the page on, two bands stand beside each other: on an ultrawide window, where every page is zoomed. */
const TWO_COLUMNS = 1560
const COLUMN_GAP = 28
const FOR_YOU = 'for-you'

/** A longer menu has a search. */
const SEARCH_FROM = 12

interface Option { id: string; name: string }

/** One choice of a topic as a button with a menu: what is chosen, or that all are. `options` are in groups, with a line between
    them. `nameOf` names one that is not an option, and all of them until moss has given the options; `also` stands under the first entry; `marked` is the option that it belongs to (Anime for Adventure Anime). */
function Choice({ label, all, chosen, marked = chosen, options, also, nameOf, onChoose }: {
  label: string; all: string; chosen: string | undefined; marked?: string | undefined; options: Option[][]; also?: MenuEntry; nameOf: (id: string) => string; onChoose: (id: string | undefined) => void
}) {
  const items: MenuEntry[] = [
    { label: all, checked: !chosen, onSelect: () => onChoose(undefined) },
    ...(also ? [also] : []),
    ...options.filter((group) => group.length > 0).flatMap((group): MenuEntry[] => [
      'separator', ...group.map(({ id, name }) => ({ label: name, key: id, checked: id === marked, onSelect: () => onChoose(id) })),
    ]),
  ]
  const name = options.flat().find((option) => option.id === chosen)?.name ?? (chosen ? nameOf(chosen) : all)
  const search = options.length === 1 && options[0]!.length > SEARCH_FROM ? { label: `Search ${label.toLowerCase()}s`, none: `There is no such ${label.toLowerCase()}.` } : undefined
  return <Menu label={label} alignStart selection="single" items={items} search={search} triggerClassName="btn" triggerLabel={`${label}: ${name}`}>{name}<ChevronIcon /></Menu>
}

/** The genre and its studio, when it came out, how it is rated, and the language. Anime has only one of those. */
function Filters({ topic, page, genres, studios, onChange }: { topic: DiscoverTopic; page: DiscoverAnswer | undefined; genres: DiscoverAnswer['genres']; studios: DiscoverAnswer['studios']; onChange: (topic: DiscoverTopic) => void }) {
  const { pins, known, toggle } = useChoices()
  const pinned = pins.some((pin) => topicKey(pin) === topicKey(topic))
  const languages = (page?.languages ?? []).map(({ code, name }) => ({ id: code, name }))
  const eras = page?.eras ?? []
  const [setsDays, setSetsDays] = useState(false)
  const days = daysOf(topic.era)
  const stepOf = ({ id }: Option) => (/^\d+$/.test(id) ? 'year' : /^\d|^before/.test(id) ? 'decade' : 'season')
  return (
    <div className="dv-filters">
      <Choice label="Genre" all="All Genres" chosen={topic.genre} marked={outerGenre(topic.genre)} options={[genres]} nameOf={genreName}
        onChoose={(genre) => onChange(withGenre(topic, genre))} />
      {topic.genre && <Choice label="Studio" all="All Studios" chosen={topic.studio} options={[studios]} nameOf={studioName} onChoose={(studio) => onChange({ ...topic, studio })} />}
      <Choice label="Released" all="Any Time" chosen={topic.era} options={['season', 'year', 'decade'].map((step) => eras.filter((era) => stepOf(era) === step))} nameOf={eraName}
        also={{ label: 'Custom Range…', checked: days !== undefined, onSelect: () => setSetsDays(true) }} onChoose={(era) => onChange({ ...topic, era })} />
      {setsDays && <DaysDialog days={days} onClose={() => setSetsDays(false)} onChoose={(era) => { setSetsDays(false); onChange({ ...topic, era }) }} />}
      <Choice label="Rating" all="Any Rating" chosen={topic.rating?.toString()} options={[RATINGS.map((rating) => ({ id: String(rating), name: `Rated ${rating}+` }))]} nameOf={(id) => `Rated ${id}+`}
        onChoose={(id) => onChange({ ...topic, rating: RATINGS.find((rating) => String(rating) === id) })} />
      {outerGenre(topic.genre) !== 'anime' && (
        <Choice label="Language" all="Any Language" chosen={topic.language} options={[languages]} nameOf={languageName} onChoose={(language) => onChange({ ...topic, language })} />
      )}
      {isNarrow(topic) && (
        <button type="button" className="btn" aria-pressed={pinned} disabled={!known || (!pinned && pins.length >= MAX_PINS)} onClick={() => toggle(topic)}>
          <PinIcon />{pinned ? 'Pinned' : 'Pin'}
        </button>
      )}
    </div>
  )
}

export function DiscoverPage() {
  const [params, setParams] = useSearchParams()
  const topic = parseTopic(Object.fromEntries(params))
  const page = useQuery(discoverQuery(topic))
  const genres = useGenres(topic?.type, page.data)
  const studios = useStudios(topic, page.data)
  const acquisition = useAcquisition()
  const { pins, view, show: showView } = useChoices()
  const [open, setOpen] = useState<Item | null>(null)
  const [box, width] = useWidth(1200)

  const show = (next: DiscoverTopic | undefined) => setParams(topicSearch(next))
  const tabs = [
    { id: FOR_YOU, label: 'For You', topic: undefined },
    ...TYPES.map(({ type, name }) => ({ id: type, label: name, topic: { type } })),
    ...pins.map((pin) => ({ id: topicKey(pin), label: topicName(pin), topic: pin })),
  ]
  const pin = topic && pins.find((one) => topicKey(one) === topicKey(topic))
  const tab = pin ? topicKey(pin) : topic?.type ?? FOR_YOU

  const columns = width >= TWO_COLUMNS ? 2 : 1
  const bandWidth = (width - (columns - 1) * COLUMN_GAP) / columns
  const rows = page.data?.rows ?? []
  const name = topic ? topicKey(topic) : FOR_YOU
  // The name of a row opens all of it, with the language and the years that are set here.
  const more = (row: Row) => row.topic && topicSearch(withGenre({ ...topic, ...row.topic }, row.topic.genre))
  const services = rows.some((row) => row.kind === 'service')
  const loading = page.isPending || waiting(page.data)
  return (
    <Frame title="Discover" tools={<ViewSwitch label="View" views={VIEWS} value={view} onChange={showView} />}>
      <div className="dv sr-wide" ref={box}>
        <Chips label="Discover" tabs={tabs} value={tab} onChange={(id) => show(tabs.find((one) => one.id === id)?.topic)} />
        {topic && <Filters topic={topic} page={page.data} genres={genres} studios={studios} onChange={show} />}
        <div className="dv" role="tabpanel" id={tabPanelId(tab)} aria-labelledby={`tab-${tab}`}>
          {page.isError && !page.data && <ErrorPanel error={page.error} title="Couldn't load Discover" onRetry={() => void page.refetch()} />}
          {loading && <p className="sr-hint" role="status">{topic ? `Looking for ${topicName(topic)}…` : 'Looking for titles you may like…'}</p>}
          {loading && <div className="dv-rows" data-columns={view === 'bands' ? columns : undefined}><RowsSkeleton view={view} width={bandWidth} /></div>}
          {page.data?.status === 'failed' && rows.length === 0 && (
            <EmptyState icon={<DiscoverIcon />}>kownip could not make your suggestions. Open this page again in a few minutes.</EmptyState>
          )}
          {page.data?.status === 'ready' && rows.length === 0 && (
            <EmptyState icon={<DiscoverIcon />}>
              {topic ? `There are not enough titles of this kind. Choose another ${topic.studio ? 'studio' : topic.rating ? 'rating' : topic.era ? 'time' : topic.language ? 'language' : 'genre'}.`
                : acquisition ? 'Watch a few films or series, and titles like them show here.' : 'Watch a few films or series, and titles like them from your libraries show here.'}
            </EmptyState>
          )}
          {rows.length > 0 && view === 'shelves' && <div className="dv-rows" key={name}>{rows.map((row) => <Shelf key={row.id} row={row} page={name} more={more(row)} onOpen={setOpen} />)}</div>}
          {rows.length > 0 && view === 'bands' && (
            <div className="dv-rows" key={name} data-columns={columns}>
              {rows.map((row) => <Band key={row.id} row={row} page={name} more={more(row)} width={bandWidth} seed={page.data?.built_at ?? ''} onOpen={setOpen} />)}
            </div>
          )}
          {services && <p className="sr-hint">Popularity from TMDB. What each service has comes from JustWatch.</p>}
        </div>
      </div>
      {open && <RequestCard key={open.id} hit={open} match={open.match} libraryItem={!open.discovery} onClose={() => setOpen(null)} />}
    </Frame>
  )
}
