// What the window knows of one title, and what can be done with it: one model for the hero, its buttons and the shelves.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { titleDetailsQuery, titleMetadataQuery, useAcquisition, useElapsed, type SearchHit, type components } from '@kow/shared'
import { cancelRequest, myRequestsQuery, requestOptionsQuery } from '../../queries/requests'
import { titleQuery } from '../../queries/titles'
import { openRequests, requestGroups, requestOffer, useCreateRequest, useNoLibraryReason, useRequestInFlight } from '../requests'
import { quietLines, type Main } from './quiet'

export type Title = components['schemas']['TitleMetadata']
export type Details = components['schemas']['TitleDetails']
export type CardHit = Pick<SearchHit, 'id' | 'kind' | 'title' | 'year' | 'poster_url' | 'library_namesake'>

/** What a window shows: a search hit, or a library title (`libraryItem`: `hit.id` is then a library film or series, and the
    window reads the metadata row it is linked to). */
export type Shown = {
  hit: CardHit
  /** How close the title is to what the person watches, and the watched titles that lead to it. Only Discover knows it. */
  match?: components['schemas']['DiscoverMatch']
  libraryItem?: boolean
  /** A title in a library has Open, which goes to its page. */
  canOpen: boolean
}

/** How long the window waits for its pictures and the library check before it shows what it has (ms). */
const CARD_WAIT = 1000

export type TitleModel = ReturnType<typeof useTitle>

export function useTitle({ hit, libraryItem, canOpen }: Shown) {
  const queryClient = useQueryClient()
  // A library title is linked to a metadata row; an unmatched one has none, and the window shows what the hit knows.
  const library = useQuery({ ...titleQuery(hit.id), enabled: !!libraryItem })
  const linked = library.data ? (library.data.kind === 'movie' ? library.data.movie : library.data.series).metadata_id : undefined
  const id = libraryItem ? linked : hit.id
  const meta = useQuery(titleMetadataQuery(id))
  const details = useQuery({ ...titleDetailsQuery(id ?? ''), enabled: !!id })
  const acquisition = useAcquisition()
  const mine = useQuery({ ...myRequestsQuery(), enabled: acquisition })
  // Which libraries can take the title, and which seasons they have: asked with the rest, so the buttons do not wait
  // for one call after another. The Request dialog reads the same answer.
  const options = useQuery({ ...requestOptionsQuery(id ?? ''), enabled: !!id && acquisition })
  const noLibrary = useNoLibraryReason(options.data)
  const quick = useCreateRequest(id ?? '')
  const inFlight = useRequestInFlight(id ?? '')
  const waited = useElapsed(CARD_WAIT)
  const cancel = useMutation({
    mutationFn: (ids: string[]) => Promise.all(ids.map(cancelRequest)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: myRequestsQuery().queryKey }),
  })

  const row: Title | undefined = details.data ?? meta.data
  const series = (row?.kind ?? hit.kind) === 'series'
  const groups = requestGroups(openRequests(mine.data?.items, id ?? ''), undefined, { reasons: false })
  // The stored row says which libraries hold the title and whether there is something to play: a request reads it again
  // (recordCreated), the details stay as they are.
  const held = meta.data?.library_items.filter((i) => i.kind !== 'episode') ?? []
  const inLibrary = libraryItem ? held.find((i) => i.id === hit.id) : held.find((i) => i.playable) ?? held[0]
  // A library title with no metadata row is one a scan found: it has its files.
  const playable = held.some((i) => i.playable) || (!!libraryItem && !id && !library.isPending)
  const openId = canOpen ? (libraryItem ? hit.id : inLibrary?.id) : undefined
  const librarySeasons = library.data?.kind === 'series' ? library.data.series.seasons : options.data?.libraries.find((l) => l.id === inLibrary?.library_id)?.seasons
  // The library check holds the buttons back, so they do not show and then go. A check that failed once or takes
  // long does not: moss refuses a request that cannot go anywhere.
  const checkingLibraries = options.isLoading && options.failureCount === 0 && !waited
  const checking = !playable && ((!!libraryItem && library.isPending) || (!!id && meta.isPending) || mine.isLoading || checkingLibraries)
  const { offer, others } = requestOffer({ data: mine.data, metadataId: id ?? '', series, options: options.data, playable })
  const asks = acquisition && !!id
  const more = asks && !checking && offer === 'more' && !(playable && !options.data)

  // The one large button. What it is not, and the title still offers, stands beside it.
  const main: Main = playable ? (openId ? 'open' : null)
    : groups.length > 0 ? 'requested'
      : checking ? (asks ? 'checking' : null)
        : !asks ? null
          : offer === 'new' ? 'request'
            : offer === 'more' ? 'more'
              : others ? 'requested' : null
  const quiet = quietLines({ playable, checking, groups, others, noLibrary, asks, needsApproval: options.data?.needs_approval })
  const seasons = [...(details.data?.seasons ?? [])].sort((a, b) => Number(a.number === 0) - Number(b.number === 0) || a.number - b.number)

  return {
    id, row, series, waited,
    name: row?.title ?? hit.title,
    year: row?.year ?? hit.year,
    details: details.data,
    detailsFailed: details.isError,
    // An unmatched library title has no details to wait for.
    settled: id ? !details.isPending : !libraryItem || !library.isPending,
    seasons,
    /** How many episodes of a season a library has, where the library says so. */
    heldOf: (number: number) => librarySeasons?.find((s) => s.number === number && s.available_count > 0),
    main, quiet, checking, groups, playable, openId,
    /** moss cannot choose the library: there are several, and none is the default. */
    needsLibrary: !!options.data && options.data.libraries.length > 1 && !options.data.defaults.library_id,
    /** "Request More…" beside another large button. */
    asksMore: more && main !== 'more',
    request: { send: () => quick.mutate({ metadata_id: id ?? '' }), pending: quick.isPending, done: quick.isSuccess, error: quick.error, busy: inFlight },
    cancel,
  }
}
