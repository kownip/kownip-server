// Manual Search: the releases the indexers have for one episode or a film, as moss judged them, to grab one by hand.
// A native table with sortable column headers (the admin DataTable lives in the admin chunk, which this page may not
// load). A press on a row asks, then grabs: no button of its own. What a release is stands in chips under its whole name, and
// why one is refused stands in the row. Like the other title dialogs
// (TitleDialog.tsx) it is a modal on a wide screen and a bottom sheet at phone width.
import { useId, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, ChevronIcon, ConfirmDialog, Drawer, RefreshIcon, Segmented, Select, useErrorToast, usePhoneLayout, useToast } from '@kow/shared'
import { sendGrab } from './searches'
import { indexerErrorText, skippedText, type FoundRelease, type GrabTarget, type ReleaseSearchResult } from '../queries/releases'
import { refreshAcquisition } from './acquisition'
import { useQualityName, useQualityRank } from './qualityNames'
import { formatBytes } from '../bytes'
import './ReleaseSearch.css'

type SortKey = 'verdict' | 'source' | 'title' | 'quality' | 'languages' | 'score' | 'size' | 'age' | 'peers' | 'group'
type Sort = { key: SortKey; dir: 'ascending' | 'descending' }
type Filter = 'all' | 'accepted'

/** Everything the list can be sorted by. `column`: it has a column of its own, the rest are chips under the name. Score and peers
    have one only where there is room (ReleaseSearch.css). Peers are there only when a torrent is in the list. */
const SORTS: Array<{ key: SortKey; label: string; column?: boolean; numeric?: boolean; first: Sort['dir'] }> = [
  { key: 'title', label: 'Release', column: true, first: 'ascending' },
  { key: 'quality', label: 'Quality', column: true, first: 'descending' },
  { key: 'size', label: 'Size', column: true, numeric: true, first: 'descending' },
  { key: 'age', label: 'Age', column: true, numeric: true, first: 'ascending' },
  { key: 'score', label: 'Score', column: true, numeric: true, first: 'descending' },
  { key: 'peers', label: 'Peers', column: true, numeric: true, first: 'descending' },
  { key: 'languages', label: 'Language', first: 'ascending' },
  { key: 'group', label: 'Group', first: 'ascending' },
  { key: 'source', label: 'Indexer', first: 'ascending' },
  { key: 'verdict', label: 'Best Match', first: 'ascending' },
]

/** Ends of a name after a hyphen that are no group: WEB-DL, Blu-Ray, DTS-HD, an episode number. */
const NO_GROUP = /^(dl|rip|ray|hd|ma|es|x|\d+|s\d+(e\d+)?|e\d+)$/i

/** The name without its release group, and the group: "[SubsPlease] Show - 02" or "Show.S01E02.1080p-VARYG". */
export function splitRelease(title: string): { name: string; group: string | null } {
  const first = /^\[([^\]]+)\]\s*(?=\S)/.exec(title)
  if (first) return { name: title.slice(first[0].length), group: first[1]! }
  // The file's extension, and a tag that a site puts after the group, are not part of it.
  const last = /-([A-Za-z0-9_]{2,24})(?:\[[^\]]*\])?(?:\.(?:mkv|mp4|avi|nzb))?$/.exec(title)
  if (last && !NO_GROUP.test(last[1]!)) return { name: title.slice(0, last.index), group: last[1]! }
  return { name: title, group: null }
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
/** A score with its sign: +10, -5, 0. */
const signed = new Intl.NumberFormat(undefined, { signDisplay: 'exceptZero' })
const languageList = (r: FoundRelease) => r.languages.join(', ')
/** The word beside the indexer when the list has both protocols: the protocol as Sonarr names it, `nzb` for a Usenet release. */
const protocolTag = (p: FoundRelease['protocol']) => (p === 'torrent' ? 'torrent' : 'nzb')

/** The release's age in minutes: moss gives it for usenet, and a publish date for both. */
export function ageMinutes(r: FoundRelease, now = Date.now()): number | null {
  if (r.age_minutes != null) return r.age_minutes
  if (!r.published) return null
  const at = Date.parse(r.published)
  return Number.isNaN(at) ? null : Math.max(0, Math.round((now - at) / 60_000))
}

export function formatAge(minutes: number | null): string {
  if (minutes == null) return '—'
  if (minutes < 60) return `${minutes} min`
  if (minutes < 60 * 24) return `${Math.floor(minutes / 60)} h`
  const days = Math.floor(minutes / (60 * 24))
  return days < 365 ? `${days} d` : `${(days / 365).toFixed(1)} y`
}

export const formatSize = (bytes: number | null) => (bytes == null ? '—' : formatBytes(bytes))

/** What a column sorts by. A missing value is null and goes last whichever way the column sorts. Quality sorts by its
    place in moss's list, worst first. */
function sortValue(r: FoundRelease, key: SortKey, qualityRank: (key: string) => number | null): string | number | null {
  switch (key) {
    case 'verdict': return r.accepted ? (r.rank ?? 0) : Number.MAX_SAFE_INTEGER
    case 'source': return `${r.protocol} ${r.indexer_name}`
    case 'title': return splitRelease(r.title).name
    case 'group': return splitRelease(r.title).group
    case 'quality': return qualityRank(r.quality)
    case 'languages': return languageList(r) || null
    case 'score': return r.score
    case 'size': return r.size
    case 'age': return ageMinutes(r)
    case 'peers': return r.protocol === 'torrent' ? r.seeders : null
  }
}

/** The releases in the order asked for. */
export function sortReleases(releases: FoundRelease[], sort: Sort, qualityRank: (key: string) => number | null): FoundRelease[] {
  const sign = sort.dir === 'ascending' ? 1 : -1
  return releases.toSorted((a, b) => {
    const x = sortValue(a, sort.key, qualityRank)
    const y = sortValue(b, sort.key, qualityRank)
    if (x == null || y == null) return x == null ? (y == null ? 0 : 1) : -1
    return sign * (typeof x === 'number' && typeof y === 'number' ? x - y : collator.compare(String(x), String(y)))
  })
}

/** How old the oldest cached answer is, in minutes, or null when every indexer was asked now. */
export function cachedMinutes(result: ReleaseSearchResult, now = Date.now()): number | null {
  const times = result.indexers_cached.map((c) => Date.parse(c.fetched_at)).filter((t) => !Number.isNaN(t))
  if (!times.length) return null
  return Math.max(1, Math.round((now - Math.min(...times)) / 60_000))
}

const releaseKey = (r: FoundRelease) => `${r.indexer_id}\u0000${r.guid}`

interface ReleaseSearchProps {
  /** What the releases are for, under the title: "S1 · E4 Pilot", or the film's name. */
  what: string
  /** A key for the search (the episode or film id), so a second open of the same modal asks moss again. */
  queryKey: readonly unknown[]
  /** Runs the search; `refresh` true asks every indexer again instead of moss's cache (Search again, Try again). */
  load: (refresh: boolean) => Promise<ReleaseSearchResult>
  /** Where moss files a grab: the episode or film it is for. */
  target: GrabTarget
  onClose: () => void
}

export function ReleaseSearch({ what, queryKey, load, target, onClose }: ReleaseSearchProps) {
  const qualityName = useQualityName()
  const qualityRank = useQualityRank()
  // The next run skips moss's cache: Search again and Try again set this, the first open does not.
  const refreshNext = useRef(false)
  // No retry, even when the server does not answer: each search asks every indexer, and indexers limit the requests.
  const search = useQuery({
    queryKey: ['release-search', ...queryKey], retry: false, staleTime: Infinity, gcTime: 0, refetchOnWindowFocus: false,
    queryFn: () => {
      const refresh = refreshNext.current
      refreshNext.current = false
      return load(refresh)
    },
  })
  const searchAgain = () => {
    refreshNext.current = true
    void search.refetch()
  }
  // The table opens by custom format score, best first: a release the profile likes more is higher.
  const [sort, setSort] = useState<Sort>({ key: 'score', dir: 'descending' })
  const [filter, setFilter] = useState<Filter>('all')
  const [grabbed, setGrabbed] = useState<ReadonlySet<string>>(() => new Set())
  const [pending, setPending] = useState<string>()
  const [confirm, setConfirm] = useState<FoundRelease>()
  const toast = useToast()
  const showError = useErrorToast()
  const captionId = useId()
  const phone = usePhoneLayout()
  const client = useQueryClient()

  const grab = async (release: FoundRelease) => {
    const key = releaseKey(release)
    setPending(key)
    try {
      const made = await sendGrab(release, target)
      setGrabbed((s) => new Set(s).add(key))
      toast(`Sent ${made.release_title} to ${made.client_name}`)
      void refreshAcquisition(client)
    } catch (err) {
      if (err instanceof ApiError && err.code === 'grab_exists') toast('This release is already being downloaded.')
      else showError(err, "Couldn't grab the release")
    } finally {
      setPending(undefined)
    }
  }

  const flip = () => setSort((s) => ({ key: s.key, dir: s.dir === 'ascending' ? 'descending' : 'ascending' }))
  const sortBy = (key: SortKey) => (sort.key === key ? flip() : setSort({ key, dir: SORTS.find((c) => c.key === key)!.first }))
  const sortLabel = SORTS.find((c) => c.key === sort.key)!.label

  const result = search.data
  const all = result?.releases ?? []
  const accepted = all.filter((r) => r.accepted).length
  const torrents = all.some((r) => r.protocol === 'torrent')
  /** One protocol for the whole list says nothing about a row. */
  const mixed = torrents && all.some((r) => r.protocol !== 'torrent')
  const sorts = torrents ? SORTS : SORTS.filter((c) => c.key !== 'peers')
  const shown = sortReleases(filter === 'accepted' ? all.filter((r) => r.accepted) : all, sort, qualityRank)
  const summary = result && `${all.length} ${all.length === 1 ? 'release' : 'releases'} from ${result.indexers_asked} ${result.indexers_asked === 1 ? 'indexer' : 'indexers'} · ${accepted} accepted`

  const cached = result ? cachedMinutes(result) : null
  const again = search.isFetching && !search.isPending
  const failure = search.error instanceof Error ? search.error.message : ''
  const actions = (
    <div className="rs-again">
      {cached != null && <span className="rs-cached">Cached results from {formatAge(cached)} ago</span>}
      <button type="button" className="btn rs-again-btn" data-material="control" disabled={search.isFetching} aria-busy={again || undefined} onClick={searchAgain}>
        <RefreshIcon />{again ? 'Searching…' : 'Search Again'}
      </button>
    </div>
  )

  return (
    <Drawer variant={phone ? 'bottom' : 'modal'} title="Manual Search" description={what} onClose={onClose} className="rs" actions={phone ? undefined : actions}>
      {/* The sheet's header has no room for the name and Search again: they go on their own row at the top of the body. */}
      {phone && (
        <div className="rs-head">
          <p className="rs-what">{what}</p>
          {actions}
        </div>
      )}
      {search.isPending && <p className="rs-state" role="status">Searching the indexers…</p>}
      {search.isError && !result && (
        <div className="rs-state" role="alert">
          <p>The search failed. {failure}</p>
          <button type="button" className="btn" onClick={searchAgain}><RefreshIcon />Try Again</button>
        </div>
      )}
      {search.isError && result && <p className="rs-failures" role="alert">Search again failed. {failure} These are the results from before.</p>}
      {result && (
        <>
          <div className="rs-bar">
            <p id={captionId} className="rs-summary">{summary}</p>
            {all.length > 0 && <div className="rs-tools">
              <Select name="Sort" value={sortLabel} items={sorts.map((c) => ({ label: c.label, checked: c.key === sort.key, onSelect: () => { if (c.key !== sort.key) sortBy(c.key) } }))} />
              <button type="button" className="icon-btn rs-turn" aria-label={`Order: ${sort.dir}`} title="Turn the Order Around" data-dir={sort.dir} onClick={flip}><ChevronIcon /></button>
              <Segmented label="Show" options={['all', 'accepted']} labels={{ all: 'All', accepted: 'Accepted Only' }} value={filter} onChange={(v) => setFilter(v as Filter)} />
            </div>}
          </div>
          {(result.indexer_errors.length > 0 || result.indexers_skipped.length > 0) && (
            <ul className="rs-failures" aria-label="Indexer Problems">
              {result.indexer_errors.map((e) => <li key={`e-${e.indexer_id}`}><b>{e.indexer_name}</b> failed. {indexerErrorText(e)}</li>)}
              {result.indexers_skipped.map((s) => <li key={`s-${s.indexer_id}`}><b>{s.indexer_name}</b> was skipped: {skippedText(s)}</li>)}
            </ul>
          )}
          {all.length === 0 && <p className="rs-state">No releases found.</p>}
          {all.length > 0 && shown.length === 0 && <p className="rs-state">No release is accepted. Choose All to see the refused releases.</p>}
          {shown.length > 0 && (
            <table className="rs-table" aria-labelledby={captionId}>
              <thead>
                <tr>
                  {sorts.filter((c) => c.column).map((c) => (
                    <th key={c.key} scope="col" className={`rs-${c.key}${c.numeric ? ' rs-num' : ''}`} aria-sort={sort.key === c.key ? sort.dir : undefined}>
                      <button type="button" className="rs-sort" onClick={() => sortBy(c.key)}>
                        {c.label}<span className="rs-arrow" aria-hidden="true" data-dir={sort.key === c.key ? sort.dir : undefined} />
                      </button>
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {shown.map((r) => {
                  const key = releaseKey(r)
                  const done = grabbed.has(key)
                  const busy = pending === key
                  const { group } = splitRelease(r.title)
                  const peers = r.protocol === 'torrent' ? `${r.seeders ?? '—'} / ${r.peers ?? '—'}` : '—'
                  const source = <>{r.indexer_name}{mixed && ` · ${protocolTag(r.protocol)}`}</>
                  return (
                    <tr key={key} data-grabbed={done || undefined} data-refused={!r.accepted || undefined}>
                      <td className="rs-title">
                        {/* Its ::after covers the row (ReleaseSearch.css), so a press anywhere in the row is a press on it. */}
                        <button type="button" className="rs-name" disabled={done || busy} aria-label={done ? `Grabbed ${r.title}` : `Grab ${r.title}`} onClick={() => setConfirm(r)}>{r.title}</button>
                        <ul className="rs-chips" aria-label="Details">
                          {(done || busy) && <li className="rs-chip" data-tone="accent">{done ? 'Grabbed' : 'Grabbing…'}</li>}
                          {group && <li className="rs-chip">{group}</li>}
                          <li className="rs-chip">{r.info_url ? <a href={r.info_url} target="_blank" rel="noreferrer noopener" aria-label={`Open on ${r.indexer_name}`}>{source}</a> : source}</li>
                          {r.languages.length > 0 && <li className="rs-chip">{languageList(r)}</li>}
                          <li className="rs-chip rs-in-column">Score {signed.format(r.score)}</li>
                          {r.protocol === 'torrent' && <li className="rs-chip rs-in-column">{r.seeders ?? '—'} seeders · {r.peers ?? '—'} peers</li>}
                          {r.custom_formats.map((cf) => <li key={cf.name} className="rs-chip">{cf.name} <b>{signed.format(cf.score)}</b></li>)}
                        </ul>
                        {!r.accepted && <ul className="rs-refused" aria-label="Refused">{r.rejections.map((x) => <li key={x.code + x.text}>{x.text}</li>)}</ul>}
                      </td>
                      <td className="rs-quality"><span className="rs-chip" data-tone={r.accepted ? 'accent' : undefined}>{qualityName(r.quality)}{r.accepted && <span className="sr">, accepted</span>}</span></td>
                      <td className="rs-num rs-size">{formatSize(r.size)}</td>
                      <td className="rs-num rs-age">{formatAge(ageMinutes(r))}</td>
                      <td className="rs-num rs-score">{signed.format(r.score)}</td>
                      {torrents && <td className="rs-num rs-peers">{peers}</td>}
                    </tr>
                  )
                })}
              </tbody>
            </table>
          )}
          <p className="sr" role="status">Sorted by {sortLabel}, {sort.dir}</p>
        </>
      )}
      {confirm && (
        <ConfirmDialog layer="page" title={confirm.accepted ? 'Grab This Release?' : 'Grab Anyway?'} confirmLabel="Grab" focusConfirm={confirm.accepted}
          onConfirm={() => { const r = confirm; setConfirm(undefined); void grab(r) }} onCancel={() => setConfirm(undefined)}>
          <p className="rs-asked">{confirm.title}</p>
          {!confirm.accepted && <><p>This release is refused:</p><ul className="rs-reasons">{confirm.rejections.map((x) => <li key={x.code + x.text}>{x.text}</li>)}</ul></>}
        </ConfirmDialog>
      )}
    </Drawer>
  )
}
