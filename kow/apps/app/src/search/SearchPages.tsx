import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { Navigate, useLocation, useNavigate, useParams, useSearchParams } from 'react-router'
import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  ApiError, CloseIcon, Drawer, ErrorPanel, SlidersIcon, describeError, Panel, PosterGrid, SearchIcon, ViewSwitch, getConfig,
  imageWidthFor, posterSrc, titleMetadataQuery, rememberSearch, searchHitPath, useAcquisition, useServerInfo, useStored,
  SEARCH_MAX, searchText, goBack, type SearchHit, type SearchKind,
} from '@kow/shared'
import { useLibraries } from '../home/useHomeRows'
import { AppShell } from '../AppShell'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { LibraryNamesake } from './LibraryNamesake'
import { RequestCard } from './RequestCard'
import { hasInfo, useMarkRequested } from './requests'
import { onlineSearchQuery, searchKeys, searchPageQuery } from '../queries/search'
import { SEARCH_VIEW } from '../storageKeys'
import { PHONE_QUERY, usePhoneLayout } from '../phone/PhoneChrome'
import './SearchPages.css'

/** The pages search opens, in the client's browse frame (the left side rail). `tools` stand at the end of the title's line. */
export function Frame({ title, tools, children }: { title: string; tools?: ReactNode; children: ReactNode }) {
  return (
    <AppShell>
      <div className="sr-page">
        {tools ? <div className="sr-head sr-wide"><h1>{title}</h1>{tools}</div> : <h1>{title}</h1>}
        {children}
      </div>
    </AppShell>
  )
}

/** Why online search did not answer, in words. */
function onlineProblem(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.code === 'rate_limited') {
      return error.retryAfter ? `Too many online searches. Try again in ${error.retryAfter} seconds.` : 'Too many online searches. Try again in a minute.'
    }
    if (error.code === 'online_search_disabled') return 'Online search is turned off on this server.'
    if (error.code === 'no_providers') return 'No metadata provider is set up on this server.'
    if (error.code === 'provider_error') return 'The metadata providers did not answer. Try again later.'
  }
  return `Couldn't search online. ${describeError(error, '').message}`
}

/** The badges of a movie or series that a library has. */
function badgesOfHit(hit: SearchHit) {
  const facts = { ...hit.badges, content_rating: hit.content_rating }
  return { badges: <PosterBadges facts={facts} />, badgeNames: <BadgeNames facts={facts} /> }
}

function Result({ hit, onOpen }: { hit: SearchHit; onOpen: () => void }) {
  const poster = posterSrc(hit.poster_url, getConfig().apiBase, imageWidthFor(80))
  return (
    <li>
      <button type="button" className="sr-hit" onClick={onOpen}>
        {poster ? <img className="sr-poster" src={poster} alt="" loading="lazy" /> : <span className="sr-poster sr-poster--empty" />}
        <span className="sr-text">
          <b>{hit.title}</b>
          <span>{hit.subtitle}</span>
          {hit.snippet?.length ? (
            <span className="sr-snippet">
              {hit.snippet.map((seg, i) => (seg.match ? <mark key={i}>{seg.text}</mark> : seg.text))}
            </span>
          ) : null}
          {!hit.discovery && hit.kind !== 'library' && hit.kind !== 'setting' && <span className="sr-state is-owned">In {hit.library_name ?? 'your library'}</span>}
        </span>
      </button>
      <LibraryNamesake hit={hit} className="sr-namesake--row" />
    </li>
  )
}

const KINDS = [
  { id: 'movie', label: 'Movies' },
  { id: 'series', label: 'Series' },
  { id: 'episode', label: 'Episodes' },
  { id: 'library', label: 'Libraries' },
] as const
const ONLINE_KINDS = ['movie', 'series']
/** Kinds a library holds as titles. Library and setting hits get their own section. */
const TITLE_KINDS: string[] = ['movie', 'series', 'episode']

type ResultView = 'list' | 'cards'

/** `hits` without repeats (same kind and id), in order; the first copy stays. */
function unique(hits: SearchHit[]): SearchHit[] {
  const seen = new Set<string>()
  return hits.filter((h) => {
    const key = `${h.kind}:${h.id}`
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

/** Router state that asks the Search page to put the cursor in its field. */
export interface SearchArrival { focusSearch?: boolean }

/** The full search page searches the catalog and, when applicable, the metadata providers. It shows the results
    of both as one set, in two sections: titles a library holds and titles no library holds. Without acquisition nobody
    can request a title, so it searches the catalog only. */
export function SearchPage() {
  const [params, setParams] = useSearchParams()
  const navigate = useNavigate()
  const libraries = useLibraries()
  const q = searchText(params.get('q') ?? '')
  const kinds = (params.get('kind') ?? '').split(',').filter(Boolean)
  const libraryId = params.get('library') ?? ''
  const acquisition = useAcquisition()
  const year = (acquisition && Number(params.get('year'))) || undefined
  const field = useRef<HTMLInputElement>(null)
  // The phone's Search tab asks for the cursor in the field.
  const { state: arrival } = useLocation()
  const focus = (arrival as SearchArrival | null)?.focusSearch === true
  useEffect(() => { if (focus) field.current?.focus() }, [focus])
  const [draft, setDraft] = useState(q)
  const [seen, setSeen] = useState(q)
  // A query set from somewhere else (a link, back and forward) replaces the draft.
  if (seen !== q) { setSeen(q); setDraft(q) }
  // Open at the start when a filter is set, but not on a phone, where Advanced is a sheet the gear opens.
  const [advanced, setAdvanced] = useState(() => (kinds.length > 0 || !!libraryId || !!year) && !window.matchMedia?.(PHONE_QUERY).matches)
  const [storedView, setView] = useStored(SEARCH_VIEW)
  // A phone always shows the list; the saved choice stays for a wider screen.
  const phone = usePhoneLayout()
  const view: ResultView = !phone && storedView === 'cards' ? 'cards' : 'list'
  const filtered = kinds.length > 0 || !!libraryId || !!year
  const patch = (changes: Record<string, string | undefined>) => {
    const next = new URLSearchParams(params)
    for (const [k, v] of Object.entries(changes)) { if (v) next.set(k, v); else next.delete(k) }
    setParams(next, { replace: true })
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const next = draft.trim()
    if (next) rememberSearch(next)
    patch({ q: next || undefined })
    // Puts the phone's keyboard away, so the results show.
    if (phone) field.current?.blur()
  }
  const toggleKind = (id: string) => patch({ kind: (kinds.includes(id) ? kinds.filter((k) => k !== id) : [...kinds, id]).join(',') || undefined })

  const owned = useInfiniteQuery({ ...searchPageQuery(q, kinds as SearchKind[], libraryId), enabled: q !== '' })
  const onlineKinds = kinds.filter((k) => ONLINE_KINDS.includes(k)) as ('movie' | 'series')[]
  const searchProviders = acquisition && !libraryId && (kinds.length === 0 || onlineKinds.length > 0)
  const res = useQuery({ ...onlineSearchQuery(q, onlineKinds, year), enabled: q !== '' && searchProviders })
  // moss stored what the providers returned, so cached type-ahead answers are out of date.
  const client = useQueryClient()
  useEffect(() => {
    if (res.data) void client.invalidateQueries({ queryKey: searchKeys.all, refetchType: 'none' })
  }, [res.data, client])
  // Use the online answer only when this search asks the providers. A disabled query still gives its cached answer.
  const online = searchProviders ? res : undefined
  const failed = online?.data?.providers.filter((p) => !p.ok) ?? []
  const catalogHits = owned.data?.pages.flatMap((p) => p.items) ?? []
  const onlineItems = online?.data?.items ?? []
  // The catalog and the providers give one set of results, split by whether a library holds the title.
  const inLibrary = unique([...catalogHits, ...onlineItems]).filter((h) => !h.discovery && TITLE_KINDS.includes(h.kind))
  const notInLibrary = useMarkRequested(acquisition ? unique([...onlineItems, ...catalogHits]).filter((h) => h.discovery) : [])
  const places = catalogHits.filter((h) => !h.discovery && !TITLE_KINDS.includes(h.kind))
  const retried = online?.data?.retried_query
  // A film or series opens its information modal (a library's too, with Open in it); any other hit opens its page.
  const [card, setCard] = useState<SearchHit | null>(null)
  const open = (h: SearchHit) => {
    if (hasInfo(h)) { setCard(h); return }
    const path = searchHitPath(h)
    if (path) navigate(path)
  }
  const list = (items: SearchHit[]) => <ul className="sr-list">{items.map((h) => <Result key={`${h.kind}:${h.id}`} hit={h} onOpen={() => open(h)} />)}</ul>
  const titles = (items: SearchHit[], label: string) => view === 'cards'
    ? <PosterGrid label={label} action={(item) => items.filter((h) => `${h.kind}:${h.id}` === item.id).map((h) => <LibraryNamesake key={item.id} hit={h} />)} items={items.map((h) => ({
        id: `${h.kind}:${h.id}`, title: h.title, detail: h.subtitle, posterUrl: h.poster_url,
        ...(h.badges ? badgesOfHit(h) : {}),
        ...(hasInfo(h) ? { onOpen: () => setCard(h) } : { href: searchHitPath(h) }),
      }))} />
    : list(items)
  const filters = (
    <div className="sr-adv" id="sr-advanced">
      <fieldset className="sr-group">
        <legend>Type</legend>
        {KINDS.map((k) => {
          return (
            <label key={k.id} className="sr-check">
              <input type="checkbox" checked={kinds.includes(k.id)} onChange={() => toggleKind(k.id)} />{k.label}
            </label>
          )
        })}
        <span className="sr-hint">None ticked searches every type.</span>
      </fieldset>
      <label className="sr-group">
        <span className="sr-legend">Library</span>
        <select value={libraryId} onChange={(e) => patch({ library: e.target.value || undefined })}>
          <option value="">All Libraries</option>
          {libraries.map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
        </select>
      </label>
      {acquisition && (
        <label className="sr-group">
          <span className="sr-legend">Year</span>
          <input type="number" inputMode="numeric" min={1870} max={2100} placeholder="Any" value={year ?? ''} onChange={(e) => patch({ year: e.target.value || undefined })} />
          <span className="sr-hint">Online results only.</span>
        </label>
      )}
    </div>
  )
  return (
    <Frame title="Search">
      <div className="sr-bar sr-wide">
        <form className="sr-form" role="search" onSubmit={submit}>
          <label className="sr-field"><SearchIcon /><input ref={field} type="search" enterKeyHint="search" aria-label="Search" maxLength={SEARCH_MAX} placeholder="Title, library or setting" value={draft} onChange={(e) => setDraft(e.target.value)} />
            {phone && draft && (
              <button type="button" className="sr-clear" aria-label="Clear Search" onPointerDown={(e) => e.preventDefault()}
                onClick={() => { setDraft(''); patch({ q: undefined }); field.current?.focus() }}><CloseIcon /></button>
            )}
          </label>
          <button type="submit" className="btn primary">Search</button>
          {!phone && <button type="button" className="btn" aria-expanded={advanced} aria-controls="sr-advanced" onClick={() => setAdvanced((v) => !v)}>Advanced</button>}
        </form>
        {phone ? (
          <button type="button" className="icon-btn sr-gear" data-material="control" aria-label="Advanced Search" aria-haspopup="dialog" onClick={() => setAdvanced(true)}>
            <SlidersIcon />{filtered && <i className="sr-gear-dot" aria-hidden="true" />}
          </button>
        ) : (
          <div className="sr-views">
            <ViewSwitch label="Show Results As" views={['list', 'cards']} value={view} onChange={setView} />
          </div>
        )}
      </div>
      {advanced && !phone && <Panel title="Advanced Search">{filters}</Panel>}
      {advanced && phone && <Drawer variant="bottom" title="Advanced Search" onClose={() => setAdvanced(false)} className="sr-adv-sheet">{filters}</Drawer>}
      {!q && <p className="sr-hint">Type a title, library or setting. Open Advanced to narrow your search.</p>}
      {q && owned.isFetching && !owned.isFetchingNextPage && <p className="sr-hint" aria-live="polite">Searching for “{q}”…</p>}
      {q && owned.isError && <ErrorPanel error={owned.error} title="Couldn't search" onRetry={() => void owned.refetch()} />}
      {q && retried && <p className="sr-hint" role="status">No title matched “{q}” online. Showing results for “{retried}”.</p>}
      {q && owned.data && (
        <Panel className="sr-wide" title="In Your Library">
          {inLibrary.length === 0 ? <p className="sr-hint">No library has a match.</p> : titles(inLibrary, 'In Your Library')}
        </Panel>
      )}
      {/* Where the catalog could not be asked either, its error above says it once. */}
      {q && (online || notInLibrary.length > 0) && !(owned.isLoadingError && online?.isError) && (
        <Panel className="sr-wide" title="Not in your library">
          {online?.isFetching && <p className="sr-hint" aria-live="polite">Searching online…</p>}
          {online?.isError && <p className="sr-error" role="alert">{onlineProblem(online.error)}</p>}
          {failed.length > 0 && <p className="sr-hint">Not answered: {failed.map((p) => `${p.name} (${p.error ?? 'failed'})`).join(', ')}</p>}
          {notInLibrary.length > 0 && titles(notInLibrary, 'Not in your library')}
          {notInLibrary.length === 0 && !online?.isFetching && !online?.isError && (!online || online.data) && <p className="sr-hint">Nothing found.</p>}
        </Panel>
      )}
      {places.length > 0 && <Panel className="sr-wide" title="Libraries and Settings">{list(places)}</Panel>}
      {owned.hasNextPage && <button type="button" className="btn" disabled={owned.isFetchingNextPage} onClick={() => void owned.fetchNextPage()}>{owned.isFetchingNextPage ? 'Loading…' : 'Show More'}</button>}
      {card && <RequestCard key={`${card.kind}:${card.id}`} hit={card} libraryItem={!card.discovery} onClose={() => setCard(null)} />}
    </Frame>
  )
}

/** `#/discover/:id`: a link to a title that no library holds. Its request card, over the search page. Without
    acquisition nothing links here, and an old link opens Home. */
export function DiscoverTitlePage() {
  const { id = '' } = useParams()
  const navigate = useNavigate()
  const server = useServerInfo()
  const res = useQuery(titleMetadataQuery(id))
  if (server.data?.acquisition === false) return <Navigate to="/" replace />
  const t = res.data
  // Back to the page that led here, when it is one of the app's.
  const close = () => void goBack(navigate, '/search')
  if (t ? t.kind !== 'movie' && t.kind !== 'series' : res.isError && res.error instanceof ApiError && res.error.status === 404) return <Frame title="Title"><p className="sr-error" role="alert">This title could not be found.</p></Frame>
  if (!t && res.isError) return <Frame title="Title"><ErrorPanel error={res.error} title="Couldn't load this title" onRetry={() => void res.refetch()} /></Frame>
  return (
    <>
      <SearchPage />
      {t && <RequestCard key={id} hit={t} onClose={close} onOpen={() => {}} />}
    </>
  )
}
