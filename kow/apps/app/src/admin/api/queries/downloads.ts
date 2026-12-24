/* The open and finished downloads (grabs) and the blocklist (moss `docs/downloaders.md`). */
import { api, pollWhile, POLL, type components } from '@kow/shared'
import { pauseGrab, removeGrab, resumeGrab, retryGrabImport } from '../../../queries/downloads'
import { useQuery, skipToken, useInfiniteQuery } from '@tanstack/react-query'
import { expectingDownloads, downloadsChanged } from '../../../changed'
import { useStreamLive } from '../../../events/EventStream'
import { useSaving } from '../useSaving'
import { acquisitionKeys } from './acquisitionKeys'

type S = components['schemas']
export type Grab = S['Grab']
export type BlocklistEntry = S['BlocklistEntry']
export type QueueEntry = S['QueueEntry']
/** A release that waits before kownip downloads it. The queue's answer lists them (`held`). */
export type HeldRelease = S['HeldRelease']

/** The most ids moss takes in one bulk delete. */
const BLOCKLIST_DELETE_MAX = 500
/** Removes the entries, at most 500 ids a call. moss skips an id it does not know: the answer lists the removed ones. */
async function deleteBlockedMany(ids: string[]) {
  const deleted: string[] = []
  for (let start = 0; start < ids.length; start += BLOCKLIST_DELETE_MAX) {
    const part = await api.post('/api/v1/admin/blocklist/delete', { body: { ids: ids.slice(start, start + BLOCKLIST_DELETE_MAX) } })
    deleted.push(...part.deleted)
  }
  return { deleted }
}

/** A grab that can still change on its own: moss follows it in the client and imports it. */
const OPEN_GRAB = new Set<Grab['state']>(['grabbed', 'downloading', 'completed', 'importing'])

/** Every grab one request made, in any state, newest first. A request makes a few grabs, so one page holds them. A grab
    change refetches it. While the event stream is down: moss polls the clients every minute, so this follows at half that
    pace while one is open. */
export function useRequestGrabs(requestId: string | undefined) {
  const live = useStreamLive('grab')
  return useQuery({
    queryKey: [...acquisitionKeys.grabs, 'request', requestId],
    queryFn: requestId ? () => api.get('/api/v1/admin/grabs', { query: { request: requestId, limit: 500 } }) : skipToken,
    refetchInterval: live ? false : pollWhile<{ items: Grab[] }>((d) => !!d?.items.some((g) => OPEN_GRAB.has(g.state)), POLL.slow),
  })
}

/** One grab, in any state, refetched in the same way. */
export function useGrabById(grab: string | undefined) {
  const live = useStreamLive('grab')
  return useQuery({
    queryKey: [...acquisitionKeys.grabs, 'one', grab],
    queryFn: grab ? () => api.get('/api/v1/admin/grabs/{id}', { path: { id: grab } }) : skipToken,
    refetchInterval: live ? false : pollWhile<Grab>((g) => !!g && OPEN_GRAB.has(g.state), POLL.slow),
  })
}

export const useBlocklist = () => useQuery({ queryKey: acquisitionKeys.blocklist, queryFn: () => api.get('/api/v1/admin/blocklist') })

/** The client reports progress on its own, with no change in moss: the queue is polled while one of these downloads. */
const transferring = (e: QueueEntry) => e.live?.status === 'downloading' || e.live?.status === 'checking'

/** The open downloads, each with what its client says now. A grab change refetches it (a new download, a new state), and
    it is polled every 10 seconds while an entry downloads, for the progress. While the event stream is down: every 10
    seconds while there is an entry or a grab may be on its way (see `expectingDownloads`), else every minute. */
export function useDownloadQueue() {
  const live = useStreamLive('grab')
  return useQuery({
    queryKey: acquisitionKeys.downloadQueue,
    queryFn: () => api.get('/api/v1/admin/download-queue'),
    refetchInterval: live
      ? pollWhile<{ items: QueueEntry[] }>((d) => !!d?.items.some(transferring), POLL.active, false)
      : pollWhile<{ items: QueueEntry[] }>((d) => !!d?.items.length || expectingDownloads()),
  })
}

/** The finished downloads, newest first, a page at a time. */
export const useHistory = () =>
  useInfiniteQuery({
    queryKey: acquisitionKeys.history,
    queryFn: ({ pageParam }) => api.get('/api/v1/admin/grabs', { query: { state: 'imported,failed,lost,removed', limit: 50, cursor: pageParam } }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  })

export const useDeleteBlocklistEntries = () => useSaving(deleteBlockedMany, [acquisitionKeys.blocklist])

export const useRemoveGrab = () =>
  useSaving(({ grab, blocklist }: { grab: string; blocklist: boolean }) => removeGrab(grab, { blocklist: blocklist ? 'search' : 'none' }), [acquisitionKeys.downloadQueue, acquisitionKeys.history, acquisitionKeys.grabs, acquisitionKeys.blocklist, acquisitionKeys.requests], downloadsChanged)

/** Download a waiting release now. */
export const useGrabHeld = () =>
  useSaving((id: string) => api.post('/api/v1/admin/held-releases/{id}/grab', { path: { id } }), [acquisitionKeys.downloadQueue, acquisitionKeys.grabs, acquisitionKeys.requests], downloadsChanged)
/** Let a waiting release go. `blocklist` also blocks it; the next one found for the item then waits. */
export const useRemoveHeld = () =>
  useSaving(({ id, blocklist }: { id: string; blocklist: boolean }) => api.delete('/api/v1/admin/held-releases/{id}', { path: { id }, query: { blocklist } }), [acquisitionKeys.downloadQueue, acquisitionKeys.blocklist, acquisitionKeys.requests], downloadsChanged)

export const useRetryGrabImport =() => useSaving(retryGrabImport, [acquisitionKeys.downloadQueue, acquisitionKeys.history, acquisitionKeys.grabs], downloadsChanged)
export const usePauseGrab = () => useSaving(pauseGrab, [acquisitionKeys.downloadQueue, acquisitionKeys.history, acquisitionKeys.grabs], downloadsChanged)
export const useResumeGrab = () => useSaving(resumeGrab, [acquisitionKeys.downloadQueue, acquisitionKeys.history, acquisitionKeys.grabs], downloadsChanged)
