import { useQuery } from '@tanstack/react-query'
import { getConfig, librariesQuery, serverInfoQuery, useStored, type PosterItem } from '@kow/shared'
import type { BadgeFacts } from '../badges/model'
import { useLibraries } from '../home/useHomeRows'
import { recentTitlesQuery, type Library } from '../queries/libraries'
import { PINS } from '../storageKeys'

export type { Library }

/** A moss server the person can browse. KOW talks to one moss today (`apiBase`), so there is one; the page is
    written for a list, so a second server only has to arrive here. */
export interface Server {
  id: string
  name: string
  host: string
  version?: string
  online: boolean
}

/** What the page shows: every library grouped by server, only the pinned ones, or one server's. */
export type Scope = 'all' | 'pinned' | (string & {})

/** One list of libraries under a server's heading. The group of a single-server or pinned page has no server. */
export interface Group {
  server?: Server
  libs: Library[]
}

const LOCAL = 'local'
/** A library's server. moss does not say, because KOW only has the one. */
export const serverOf = () => LOCAL

export function useServers(): Server[] {
  const info = useQuery(serverInfoQuery())
  const host = new URL(getConfig().apiBase || '/', window.location.href).host
  return [{ id: LOCAL, name: info.data?.name || 'kownip', host, version: info.data?.version, online: true }]
}

/** Library ids pinned to Browse, kept in this browser. moss has no key for them yet (`MOSS-REQUESTS.md`). */
export function usePins() {
  const [pins, setPins] = useStored(PINS)
  return {
    pins,
    isPinned: (id: string) => pins.includes(id),
    toggle: (id: string) => setPins((previous) => (previous.includes(id) ? previous.filter((p) => p !== id) : [...previous, id])),
  }
}

/** Where a scope lives: `#/library` for all, `?scope=` for the rest (`/library/:id` is a library's titles). */
export const scopePath = (scope: Scope) => (scope === 'all' ? '/library' : `/library?scope=${encodeURIComponent(scope)}`)

export const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name)

/** The page's title and its groups for a scope. An unknown scope is "all". */
export function scopeGroups(scope: Scope, servers: Server[], libs: Library[], pins: string[]): { title: string; groups: Group[] } {
  const server = servers.find((s) => s.id === scope)
  if (scope === 'pinned') return { title: 'Pinned', groups: [{ libs: libs.filter((l) => pins.includes(l.id)).sort(byName) }] }
  if (server) return { title: server.name, groups: [{ libs: libs.filter(() => serverOf() === server.id).sort(byName) }] }
  return { title: 'All libraries', groups: servers.map((s) => ({ server: s, libs: libs.filter(() => serverOf() === s.id).sort(byName) })) }
}

/** What a library counts: movies, or series for a shows library. */
export function titleCount(lib: Library): number | undefined {
  return lib.kind === 'movies' ? lib.counts?.movies : lib.counts?.series
}

export function countText(lib: Library): string {
  const n = titleCount(lib)
  if (n === undefined) return lib.kind === 'movies' ? 'Movies' : 'Series'
  const word = lib.kind === 'movies' ? (n === 1 ? 'movie' : 'movies') : 'series'
  return `${n.toLocaleString('en-US')} ${word}`
}

const plural = (n: number, word: string) => `${n.toLocaleString('en-US')} ${word}${n === 1 ? '' : 's'}`
const sizeText = (bytes: number) => {
  const gb = bytes / 1e9
  return gb >= 1000 ? `${(gb / 1000).toFixed(1)} TB` : gb >= 1 ? `${Math.round(gb).toLocaleString('en-US')} GB` : `${Math.max(1, Math.round(bytes / 1e6))} MB`
}

/** What a library holds beyond its title count: seasons and episodes, and the bytes on disk. Empty when moss counted nothing. */
export function detailText(lib: Library): string {
  const c = lib.counts
  const parts = [
    lib.kind === 'shows' && c?.seasons !== undefined ? plural(c.seasons, 'season') : '',
    lib.kind === 'shows' && c?.episodes !== undefined ? plural(c.episodes, 'episode') : '',
    lib.size_bytes !== undefined ? sizeText(lib.size_bytes) : '',
  ]
  return parts.filter(Boolean).join(' · ')
}

const UNITS: [number, Intl.RelativeTimeFormatUnit][] = [[86_400_000, 'day'], [3_600_000, 'hour'], [60_000, 'minute']]
/** "2 hours ago", or "just now" inside a minute; nothing when there is no date. */
export function agoText(iso: string | undefined, now = Date.now()): string | undefined {
  if (!iso) return undefined
  const diff = now - new Date(iso).getTime()
  const [ms, unit] = UNITS.find(([size]) => diff >= size) ?? []
  if (!ms || !unit) return 'just now'
  return new Intl.RelativeTimeFormat('en', { numeric: 'auto' }).format(-Math.floor(diff / ms), unit)
}

/** A library's newest titles, for a poster strip. Off until `enabled`, so a folded or unselected library asks nothing. */
/** A poster of a library's strip, with what its badges can say. */
export interface RecentTitle extends PosterItem { facts: BadgeFacts }

export function useRecentTitles(libraryId: string, limit: number, enabled = true) {
  return useQuery({
    ...recentTitlesQuery(libraryId, limit),
    enabled,
    select: (page): RecentTitle[] => page.items.map((t) => ({
      id: t.id, title: t.title, detail: t.year ? String(t.year) : undefined, posterUrl: t.poster_url, flag: t.available === false ? 'Requested' : undefined, href: `/title/${t.id}`,
      state: t.kind === 'series' ? { collapseHero: true } : undefined, facts: { ...t.badges, content_rating: t.content_rating },
    })),
  })
}

/** The libraries query itself, for a page that shows its loading and failure. Shares the cache with `useLibraries`. */
export function useLibraryList() {
  return useQuery({ ...librariesQuery(), select: (data) => data.items, staleTime: 60_000 })
}

export { useLibraries }
