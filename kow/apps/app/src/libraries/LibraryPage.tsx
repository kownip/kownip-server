import { useMemo, useState, type CSSProperties } from 'react'
import { Link, Navigate, useParams, useSearchParams } from 'react-router'
import { keepPreviousData, useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { CheckIcon, DotsIcon, Drawer, Menu, ErrorPanel, SlidersIcon, Select, SkeletonBar, Surface, getConfig, imageWidthFor, posterSrc, scrollBehavior, useAcquisition, useDebounced, type MenuEntry, type components } from '@kow/shared'
import { AppShell } from '../AppShell'
import { BadgeNames, PosterBadges } from '../badges/PosterBadges'
import { SIZE_SCALE, cardCssWidth, useCardSize, useWindowCardScale } from '../cardSize'
import { allTitlesQuery, libraryCollectionsQuery, libraryGenresQuery, type TitleSort } from '../queries/libraries'
import { titleQuery } from '../queries/titles'
import { useTitleMore } from '../title/titleMore'
import { LibraryActions } from './LibraryActions'
import { LibraryInfo } from './LibraryInfo'
import { agoText, countText, scopePath, useLibraryList, usePins, useServers, type Library } from './model'
import { libraryArrowNavigation } from './libraryArrowNavigation'
import { usePhoneLayout } from '../phone/PhoneChrome'
import './LibraryPage.css'

type Collection = components['schemas']['Collection']
type Title = components['schemas']['Title']

/** The sort choices. `shows` marks a choice that only a shows library offers. */
const SORTS: { id: TitleSort; label: string; shows?: true }[] = [
  { id: 'title', label: 'Title A–Z' },
  { id: 'release_desc', label: 'Release Year' },
  { id: 'added_desc', label: 'Date Added' },
  { id: 'episode_added_desc', label: 'Latest Episode Added', shows: true },
  { id: 'episode_aired_desc', label: 'Latest Episode Aired', shows: true },
  { id: 'rating_desc', label: 'Rating' },
]
const sortsFor = (kind: Library['kind']) => (kind === 'shows' ? SORTS : SORTS.filter((s) => !s.shows))
const hueOf = (text: string) => [...text].reduce((h, ch) => (h * 31 + ch.charCodeAt(0)) % 360, 0)
const tint = (text: string, shift = 0) => ({ '--h': (hueOf(text) + shift) % 360 }) as CSSProperties
const letterOf = (title: string) => (/[a-z]/i.test(title.charAt(0)) ? title.charAt(0).toUpperCase() : '#')

/** A title as a poster card that opens its page. Styled like a home poster; without art it is a tint with the title.
    `width` is how wide the poster is drawn, in CSS pixels. */
function TitleCard({ t, width }: { t: Title; width: number }) {
  const art = t.poster_url ? posterSrc(t.poster_url, getConfig().apiBase, imageWidthFor(width)) : undefined
  const style = art ? { backgroundImage: `url("${art}")`, backgroundSize: 'cover' } : undefined
  // The full title loads when the pointer or focus reaches the card, so its ⋯ menu is complete by the time it opens.
  const [wanted, setWanted] = useState(false)
  const want = () => setWanted(true)
  const facts = { ...t.badges, content_rating: t.content_rating }
  return (
    <div className="lp-item" onPointerEnter={want} onFocus={want}>
      <Link to={`/title/${t.id}`} state={t.kind === 'series' ? { collapseHero: true } : undefined} className="lp-card" data-press="parent" data-letter={letterOf(t.title)}>
        <span className="lp-art" data-material="tile" style={{ ...tint(t.title), ...style }}>
          {t.available === false && <span className="poster-flag">Requested</span>}
          {!art && <span className="lp-ph"><b>{t.title}</b>{t.year ? <small>{t.year}</small> : null}</span>}
          <PosterBadges facts={facts} />
        </span>
        <span className="lp-cap">
          <span className="lp-name">{t.title}</span>
          {t.year ? <span className="lp-year">{t.year}</span> : null}
        </span>
        <BadgeNames facts={facts} />
      </Link>
      <TitleCardMore t={t} load={wanted} onOpen={want} />
    </div>
  )
}

/** The card's ⋯ menu: the same entries as the title page's More (titleMore.tsx). It sits over the poster's bottom
    right corner, outside the card's link, and shows on hover and keyboard focus. */
function TitleCardMore({ t, load, onOpen }: { t: Title; load: boolean; onOpen: () => void }) {
  const queryClient = useQueryClient()
  const title = useQuery({ ...titleQuery(t.id), enabled: load })
  const { more, dialogs } = useTitleMore({
    kind: t.kind, id: t.id, name: t.title, title: title.data,
    onDeleted: () => void queryClient.invalidateQueries({ queryKey: ['library-all'] }),
  })
  // The dialogs sit outside the overlay, which lets clicks through (pointer-events: none) and would pass that on.
  return (<>
    <div className="lp-card-more">
      <Menu label={`${t.title} actions`} triggerLabel={`More Actions for ${t.title}`} triggerClassName="lp-card-more-btn" triggerMaterial="control" alignStart={false} items={more}
        onOpenChange={(open) => { if (open) onOpen() }}>
        <DotsIcon />
      </Menu>
    </div>
    {dialogs}
  </>)
}

/** One choice in the phone's sort sheet: a row with a check on the chosen one. */
function SheetChoices({ label, items }: { label: string; items: MenuEntry[] }) {
  const rows = items.flatMap((item) => (item !== 'separator' && 'onSelect' in item ? [item] : []))
  return (
    <section className="lp-sheet-group" aria-label={label}>
      <h3>{label}</h3>
      <ul>
        {rows.map((item) => (
          <li key={item.label}>
            <button type="button" className="lp-sheet-row" aria-pressed={!!item.checked} onClick={item.onSelect}>
              <span>{item.label}</span>{item.checked && <CheckIcon />}
            </button>
          </li>
        ))}
      </ul>
    </section>
  )
}

/** How much a poster grows at most to fill its row above the phone layout (`.lp-grid` in LibraryPage.css). */
const POSTER_GROW = 7 / 6

/** The titles of the library, sorted and narrowed by genre, collection or a search, a page at a time. */
function Titles({ lib, collections, params, setParams }: { lib: Library; collections: Collection[]; params: URLSearchParams; setParams: (next: URLSearchParams) => void }) {
  const options = sortsFor(lib.kind)
  const sort = options.find((s) => s.id === params.get('sort'))?.id ?? 'title'
  const genre = params.get('genre') ?? ''
  const collection = params.get('collection') ?? ''
  const [find, setFind] = useState('')
  const phone = usePhoneLayout()
  const [sheet, setSheet] = useState(false)
  const size = useCardSize()
  const posterWidth = cardCssWidth(size, false, phone, useWindowCardScale()) * (phone ? 1 : POSTER_GROW)
  const requested = useAcquisition()
  // moss searches the whole library, not only the pages that are loaded. An empty box asks for every title at once.
  const wanted = find.trim()
  const settled = useDebounced(wanted)
  const search = wanted && settled
  const query = useInfiniteQuery({ ...allTitlesQuery({ id: lib.id, sort, genre, collection, requested, find: search }), placeholderData: keepPreviousData })
  // What is on screen answers an earlier search, sort or filter.
  const stale = wanted !== search || query.isPlaceholderData
  const loaded = useMemo(() => query.data?.pages.flatMap((p) => p.items) ?? [], [query.data])
  // moss has no list of a library's genres, so the menu offers those on the first page of its titles.
  const seen = useQuery(libraryGenresQuery(lib.id, requested))
  const genres = useMemo(() => [...new Set((seen.data?.items ?? []).flatMap((t) => t.genres))].sort(), [seen.data])
  const set = (key: string, value: string) => {
    const next = new URLSearchParams(params)
    if (value) next.set(key, value)
    else next.delete(key)
    setParams(next)
  }
  const sorts: MenuEntry[] = options.map((s) => ({ label: s.label, checked: s.id === sort, onSelect: () => set('sort', s.id === 'title' ? '' : s.id) }))
  const genreItems: MenuEntry[] = [{ label: 'All Genres', checked: !genre, onSelect: () => set('genre', '') }, ...genres.map((g) => ({ label: g, checked: g === genre, onSelect: () => set('genre', g) }))]
  const collectionItems: MenuEntry[] = [{ label: 'All', checked: !collection, onSelect: () => set('collection', '') }, ...collections.map((c) => ({ label: c.name, checked: c.id === collection, onSelect: () => set('collection', c.id) }))]
  const letters = new Set(loaded.map((t) => letterOf(t.title)))
  const jump = (letter: string) => document.querySelector(`.lp-grid [data-letter="${letter}"]`)?.scrollIntoView({ behavior: scrollBehavior(), block: 'start' })
  const sortLabel = options.find((s) => s.id === sort)!.label
  const filtered = [genre, collections.find((c) => c.id === collection)?.name].filter(Boolean).join(' · ')
  return (
    <>
      {phone ? (
        <div className="lp-tools lp-tools--phone" role="toolbar" aria-label="Sort and Filter">
          <span className="lp-grow" />
          <button type="button" className="lp-chip" aria-haspopup="dialog" onClick={() => setSheet(true)}>
            <SlidersIcon /><span>{filtered ? `${sortLabel} · ${filtered}` : sortLabel}</span>
          </button>
        </div>
      ) : <div className="lp-tools" role="toolbar" aria-label="Sort and Filter">
        <Select name="Genre" value={genre || 'All Genres'} items={genreItems} navigateOnArrows />
        {collections.length > 0 && <Select name="Collection" value={collections.find((c) => c.id === collection)?.name ?? 'All'} items={collectionItems} navigateOnArrows />}
        <span className="lp-grow" />
        <label className="lp-find"><span className="sr">Find in {lib.name}</span><input type="search" maxLength={200} placeholder={`Find in ${lib.name}`} value={find} onChange={(e) => setFind(e.target.value)} /></label>
        <Select name="Sort By" value={sortLabel} items={sorts} navigateOnArrows />
      </div>}
      {sheet && (
        <Drawer variant="bottom" title="Sort and Filter" onClose={() => setSheet(false)} className="lp-sheet">
          <SheetChoices label="Sort By" items={sorts} />
          {genres.length > 0 && <SheetChoices label="Genre" items={genreItems} />}
          {collections.length > 0 && <SheetChoices label="Collection" items={collectionItems} />}
        </Drawer>
      )}
      {query.isLoadingError ? <ErrorPanel error={query.error} title="Couldn't load this library's titles" onRetry={() => void query.refetch()} />
        : query.isPending || (stale && loaded.length === 0) ? <Surface className="lp-skeleton" aria-hidden="true">{[70, 55, 62, 48].map((w) => <SkeletonBar key={w} width={`${w}%`} />)}</Surface>
        : loaded.length === 0 ? <p className="lp-note">No titles match.</p>
        : (
          <div className="lp-layout" data-rail-entry aria-busy={stale || undefined}>
            <div className="lp-grid" style={{ '--cs': SIZE_SCALE[size] } as CSSProperties}>{loaded.map((t) => <TitleCard key={t.id} t={t} width={posterWidth} />)}</div>
            {sort === 'title' && !phone && (
              <div className="lp-az" role="group" aria-label="Jump to Letter">
                {['#', ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'].map((c) => <button key={c} type="button" disabled={!letters.has(c)} aria-label={`Jump to ${c}`} onClick={() => jump(c)}>{c}</button>)}
              </div>
            )}
          </div>
        )}
      {query.hasNextPage && <div className="lp-more"><button type="button" className="btn" disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>{query.isFetchingNextPage ? 'Loading…' : 'Load More'}</button></div>}
    </>
  )
}

/** `#/library/:id`: the work on one library itself: its titles, sorted and narrowed by genre or collection. Mini home
    pages are the shortcut pages, not this one. */
export function LibraryPage() {
  const { id = '' } = useParams()
  const [params, setParams] = useSearchParams()
  const list = useLibraryList()
  const servers = useServers()
  const { isPinned, toggle } = usePins()
  const [info, setInfo] = useState(false)
  const lib = list.data?.find((l) => l.id === id)
  const collections = useQuery({ ...libraryCollectionsQuery(id), enabled: lib?.kind === 'movies' })
  if (list.data && !lib) return <Navigate to={scopePath('all')} replace />
  const ago = agoText(lib?.last_scan_at)
  const server = servers[0]!
  return (
    <AppShell>
      <div className="lp-page" role="presentation" onKeyDown={libraryArrowNavigation}>
        <header className="lp-top">
          <div>
            <p className="lp-crumb"><Link to="/library">Browse</Link> › {server.name}</p>
            <h1>{lib?.name ?? 'Library'}</h1>
            {lib && <p className="lp-lead">{countText(lib)}{ago ? ` · scanned ${ago}` : ''}</p>}
          </div>
          {lib && <LibraryActions manage lib={lib} pinned={isPinned(lib.id)} onPin={() => toggle(lib.id)} onInfo={() => setInfo(true)} />}
        </header>
        {lib && <Titles key={lib.id} lib={lib} collections={collections.data?.items ?? []} params={params} setParams={setParams} />}
        {info && lib && <LibraryInfo lib={lib} server={server} onClose={() => setInfo(false)} />}
      </div>
    </AppShell>
  )
}
