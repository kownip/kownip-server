// The Watch Party calls to moss. The socket itself is in watch-party/socket.ts.
import { skipToken, useMutation, useQueries, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'
import { markOld } from '../changed'
import { socketUrl } from './sockets'
import { api, apiUrl, getConfig, imageWidthFor, on404, posterSrc, type components } from '@kow/shared'
import { loadEpisode, loadItem, loadMovie, loadSeries, type Episode, type Movie } from './titleCalls'

export type WatchPartyListEntry = components['schemas']['WatchPartyListEntry']
export type WatchPartyInvitable = components['schemas']['WatchPartyInvitable']
export type WatchPartyItemRef = components['schemas']['WatchPartyItemRef']

export const listWatchPartyRooms = () => api.get('/api/v1/watch-party/rooms').then((r) => r.items)

/** The caller's room, or null when they are in none (moss answers 404 `not_in_room`). */
export const currentWatchPartyRoom = () => api.get('/api/v1/watch-party/rooms/current').catch(on404(null))

/** The code is read without regard to case, dashes or spaces: send what was typed, trimmed. */
export const previewWatchPartyRoom = (code: string) => api.get('/api/v1/watch-party/rooms/by-code/{code}', { path: { code: code.trim() } })

export const createWatchPartyRoom = (body: components['schemas']['WatchPartyCreate']) => api.post('/api/v1/watch-party/rooms', { body })

export const WATCH_PARTY_KEYS = { list: ['watch-party-rooms'], current: ['watch-party-current'], preview: ['watch-party-preview'], invitable: ['watch-party-invitable'], leaves: ['watch-party-leaves'] } as const

/** The rooms this user may join. The event stream says when they change (`watch_party`, events/refresh.ts); the read on
    window focus is for a page whose stream is down. */
export const useWatchPartyList = (enabled = true) =>
  useQuery({ queryKey: WATCH_PARTY_KEYS.list, queryFn: listWatchPartyRooms, enabled, staleTime: 15_000, refetchOnWindowFocus: true })

/** The room this user is a member of, or null. */
export const useCurrentWatchPartyRoom = (enabled = true) =>
  useQuery({ queryKey: WATCH_PARTY_KEYS.current, queryFn: currentWatchPartyRoom, enabled, staleTime: 15_000, refetchOnWindowFocus: true })

/** The users a host can invite, with whether each can open the room's title. Only a host-like member gets an answer. */
export const useInvitable = (roomId: string | undefined) =>
  useQuery({
    queryKey: [...WATCH_PARTY_KEYS.invitable, roomId],
    queryFn: roomId ? () => api.get('/api/v1/watch-party/rooms/{id}/invitable', { path: { id: roomId } }).then((r) => r.items) : skipToken,
    staleTime: 5_000,
  })

/** The title of an item by id (a movie, else an episode), for the question about sharing it. Undefined until loaded. */
async function itemTitle(id: string): Promise<string> {
  const item = await loadItem(id)
  return item.kind === 'movie' ? item.movie.title : item.episode.title
}

export const useItemTitle = (id: string | number | undefined) =>
  useQuery({ queryKey: ['watch-party-item-title', String(id)], queryFn: () => itemTitle(String(id)), enabled: id !== undefined, staleTime: 60_000 })

/** What the room's widgets show of its title: pictures to try in order, and the length of the room's file. `stills`: the
    episode still, then the show's backdrop and poster (the Now Playing card). `posters`: the poster first (the pill). */
export interface RoomItem { stills: string[]; posters: string[]; durationMs?: number }

async function roomItem(id: string, kind: string | undefined, fileId: string | null): Promise<RoomItem> {
  const base = getConfig().apiBase
  const length = (info: Movie | Episode) => {
    const file = info.files.find((f) => f.id === fileId) ?? info.files[0]
    return file?.duration_ms ?? (info.runtime_s ? info.runtime_s * 1000 : undefined)
  }
  const width = imageWidthFor(120) // the widest place a room's picture is drawn
  const pics = (urls: (string | undefined)[]) => urls.map((u) => posterSrc(u, base, width)).filter((u): u is string => !!u)
  const ofMovie = (m: Movie) => ({ stills: pics([m.backdrop_url, m.poster_url]), posters: pics([m.poster_url, m.backdrop_url]), durationMs: length(m) })
  const ofEpisode = (e: Episode) => {
    const series = `/images/series/${encodeURIComponent(e.series_id)}`
    return { stills: pics([e.thumb_url, `${series}/backdrop`, `${series}/poster`]), posters: pics([`${series}/poster`, `${series}/backdrop`, e.thumb_url]), durationMs: length(e) }
  }
  if (kind === 'episode') return ofEpisode(await loadEpisode(id))
  if (kind === 'movie') return ofMovie(await loadMovie(id))
  const item = await loadItem(id)
  return item.kind === 'movie' ? ofMovie(item.movie) : ofEpisode(item.episode)
}

export const useRoomItem = (id: string | number | null | undefined, kind: string | undefined, fileId: string | number | null | undefined) =>
  useQuery({
    queryKey: ['watch-party-item', String(id), kind, fileId == null ? null : String(fileId)],
    queryFn: () => roomItem(String(id), kind, fileId == null ? null : String(fileId)),
    enabled: id != null, staleTime: 5 * 60_000,
  })

/** What a queue card shows of a title: its name, a second line (an episode's number and name) and pictures to try in order. */
export interface QueueCard { title: string; sub?: string; srcs: string[] }

async function queueCard(id: string): Promise<QueueCard> {
  const base = getConfig().apiBase
  const width = imageWidthFor(160)
  const pics = (urls: (string | undefined)[]) => urls.map((u) => posterSrc(u, base, width)).filter((u): u is string => !!u)
  const item = await loadItem(id)
  if (item.kind === 'movie') {
    const m = item.movie
    return { title: m.title, sub: m.year ? String(m.year) : undefined, srcs: pics([m.backdrop_url, m.poster_url]) }
  }
  const e = item.episode
  const series = `/images/series/${encodeURIComponent(e.series_id)}`
  const show = await loadSeries(e.series_id).then((s) => s.title, () => undefined)
  const number = typeof e.number === 'number' ? `E${e.number}` : undefined
  return {
    title: show ?? e.title,
    sub: show ? [number, e.title].filter(Boolean).join(' \u00b7 ') : number,
    srcs: pics([e.thumb_url, `${series}/backdrop`, `${series}/poster`]),
  }
}

export const useQueueCard = (id: string | number | null | undefined) =>
  useQuery({ queryKey: ['watch-party-queue-card', String(id)], queryFn: () => queueCard(String(id)), enabled: id != null, staleTime: 5 * 60_000 })

/** `useQueueCard` for several titles at once (the host's list of requests). */
export const useQueueCards = (ids: (string | number)[]) =>
  useQueries({ queries: ids.map((id) => ({ queryKey: ['watch-party-queue-card', String(id)], queryFn: () => queueCard(String(id)), staleTime: 5 * 60_000 })) }).map((q) => q.data)

function refreshWatchPartyRooms(client: QueryClient) {
  markOld(client, WATCH_PARTY_KEYS.preview)
  return Promise.all([client.invalidateQueries({ queryKey: WATCH_PARTY_KEYS.list }), client.invalidateQueries({ queryKey: WATCH_PARTY_KEYS.current })])
}

export function useCreateWatchPartyRoom() {
  const client = useQueryClient()
  return useMutation({
    mutationFn: createWatchPartyRoom,
    onSuccess: () => refreshWatchPartyRooms(client),
  })
}

/** Call after a join or a leave: the lists and the room's preview change. */
export function useRefreshWatchPartyRooms() {
  const client = useQueryClient()
  return () => refreshWatchPartyRooms(client)
}

/** The socket address of a room. The scheme follows the API base (or the page when the base is empty). */
export const watchPartySocketUrl = (id: string, code?: string, base?: string, page?: Pick<Location, 'protocol' | 'host'>): string =>
  socketUrl(apiUrl('/api/v1/watch-party/rooms/{id}/ws', { path: { id }, query: { code: code || undefined } }), base, page)
