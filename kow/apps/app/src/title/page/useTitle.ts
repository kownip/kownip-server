// What the page knows of a title, and what can be asked for: one model for a title that a library holds and for one that none holds. The same
// page goes from the second to the first when a request is made, without a new address.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { POLL, titleDetailsQuery, titleMetadataQuery, useAcquisition, useElapsed, type components } from '@kow/shared'
import { cancelRequest, myRequestsQuery, requestOptionsQuery } from '../../queries/requests'
import { titleQuery } from '../../queries/titles'
import { openRequests, requestGroups, requestOffer, useCreateRequest, useNoLibraryReason, useRequestInFlight } from '../../search/requests'
import type { Found } from '../found'
import { titlePeek } from '../transition'
import { quietLines, type Main } from './quiet'

export type Title = components['schemas']['TitleMetadata']
export type Details = components['schemas']['TitleDetails']

/** What the address names: a library's film or series, or (`discovery`) the metadata row of a title. */
export type Shown = { id: string; discovery: boolean; found?: Found }

/** How long the page waits for its pictures and the library check before it shows what it has (ms). */
const WAIT = 1000

export type TitleModel = ReturnType<typeof useTitle>

export function useTitle({ id: address, discovery, found }: Shown) {
  const queryClient = useQueryClient()
  const acquisition = useAcquisition()
  const mine = useQuery({ ...myRequestsQuery(), enabled: acquisition })
  const library = useQuery({ ...titleQuery(address), enabled: !discovery })
  const linked = library.data ? (library.data.kind === 'movie' ? library.data.movie : library.data.series).metadata_id : undefined
  const id = discovery ? address : linked
  const groups = requestGroups(openRequests(mine.data?.items, id ?? ''), undefined, { reasons: false })
  const meta = useQuery({
    ...titleMetadataQuery(id),
    // A request that was approved gives the title its place in the library: the page becomes that title's.
    refetchInterval: (query) => (discovery && groups.length > 0 && !query.state.data?.library_items.some((i) => i.kind !== 'episode') ? POLL.watch : false),
  })
  const held = meta.data?.library_items.filter((i) => i.kind !== 'episode') ?? []
  const inLibrary = discovery ? held.find((i) => i.playable) ?? held[0] : held.find((i) => i.id === address)
  const libraryId = discovery ? inLibrary?.id : address
  // The same title by its own id: what Discover opened turns into the library's page.
  const own = useQuery({ ...titleQuery(libraryId ?? ''), enabled: !!libraryId })
  const loaded = libraryId ? own.data : undefined
  const info = loaded && (loaded.kind === 'movie' ? loaded.movie : loaded.series)

  const details = useQuery({ ...titleDetailsQuery(id ?? ''), enabled: !!id })
  // Which libraries can take the title, and which seasons they have: asked with the rest, so the buttons do not wait
  // for one call after another. The Request dialog reads the same answer.
  const options = useQuery({ ...requestOptionsQuery(id ?? ''), enabled: !!id && acquisition })
  const noLibrary = useNoLibraryReason(options.data)
  const quick = useCreateRequest(id ?? '')
  const inFlight = useRequestInFlight(id ?? '')
  const waited = useElapsed(WAIT)
  const cancel = useMutation({
    mutationFn: (ids: string[]) => Promise.all(ids.map(cancelRequest)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: myRequestsQuery().queryKey }),
  })

  const row: Title | undefined = details.data ?? meta.data
  const peek = titlePeek(address)
  const series = (loaded?.kind ?? row?.kind ?? found?.kind) === 'series'
  const playable = loaded
    ? (loaded.kind === 'movie' ? loaded.movie.files.length > 0 : loaded.series.seasons.some((s) => s.available_count > 0))
    : held.some((i) => i.playable)
  // The library check holds the buttons back, so they do not show and then go. A check that failed once or takes
  // long does not: moss refuses a request that cannot go anywhere.
  const checkingLibraries = options.isLoading && options.failureCount === 0 && !waited
  const checking = !playable && ((!!libraryId && own.isPending) || (!discovery && library.isPending) || (!!id && meta.isPending) || mine.isLoading || checkingLibraries)
  const { offer, others } = requestOffer({ data: mine.data, metadataId: id ?? '', series, options: options.data, playable })
  const asks = acquisition && !!id
  const more = asks && !checking && offer === 'more' && !(playable && !options.data)

  // The large button of a title that does not play. What it is not, and the title still offers, stands beside it.
  const main: Main = playable ? null
    : groups.length > 0 ? 'requested'
      : checking ? (asks ? 'checking' : null)
        : !asks ? null
          : offer === 'new' ? 'request'
            : offer === 'more' ? 'more'
              : others ? 'requested' : null
  const quiet = libraryId ? [] : quietLines({ checking, groups, others, noLibrary, asks, needsApproval: options.data?.needs_approval })
  const seasons = [...(details.data?.seasons ?? [])].sort((a, b) => Number(a.number === 0) - Number(b.number === 0) || a.number - b.number)
  // The library's own picture is what its person may have chosen. It stands for the provider's first one, which is most often the same.
  const provided = details.data?.scenes ?? (details.data?.backdrop_url ? [details.data.backdrop_url] : [])
  const pictures = info?.backdrop_url ? [info.backdrop_url, ...provided.slice(1)] : provided
  const voted = info?.ratings[0]?.value

  return {
    id, libraryId, row, loaded, series, waited, pictures,
    /** The page cannot be read, and why. */
    error: loaded || row ? null : discovery ? meta.error ?? own.error : library.error,
    retry: () => void (discovery ? meta : library).refetch(),
    /** It is a season or an episode: no page of its own. */
    other: discovery && !!row && row.kind !== 'movie' && row.kind !== 'series',
    name: info?.title ?? row?.title ?? found?.title ?? peek?.title ?? '',
    year: info?.year ?? row?.year ?? found?.year ?? peek?.year,
    overview: info?.overview ?? row?.overview,
    genres: info?.genres.length ? info.genres : row?.genres ?? [],
    rated: info?.content_rating ?? row?.content_rating,
    // 0 is a title that nobody has rated yet.
    rating: voted && voted <= 10 ? { value: voted } : details.data?.rating,
    logo: info?.logo_url ?? details.data?.logo_url,
    // The poster that was clicked stays: the provider's is often another picture, and a swap reads as a flicker.
    poster: found?.poster_url ?? info?.poster_url ?? row?.poster_url,
    match: found?.match,
    namesake: !playable && !libraryId && found ? { title: found.title, library_namesake: found.library_namesake } : undefined,
    details: details.data,
    detailsFailed: details.isError,
    /** Everything is that will be. An unmatched library title has no details to wait for. */
    settled: id ? !details.isPending : !discovery && !library.isPending,
    seasons,
    main, quiet, checking, groups, playable,
    /** moss cannot choose the library: there are several, and none is the default. */
    needsLibrary: !!options.data && options.data.libraries.length > 1 && !options.data.defaults.library_id,
    /** "Request More…" beside another large button. */
    asksMore: more && main !== 'more',
    request: { send: () => quick.mutate({ metadata_id: id ?? '' }), pending: quick.isPending, done: quick.isSuccess, error: quick.error, busy: inFlight },
    cancel,
  }
}
