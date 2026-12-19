/* The bug reports for testers: only in a build with `__BUG_REPORTS__`. The shapes are in bug-reports/wire.ts, not in the
   API spec, so these calls do not go through the typed client. */
import { queryOptions, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, NetworkError, POLL, errorFromResponse, getConfig, requestInfo, requestWithStatus, type MossRequestInit } from '@kow/shared'
import { NEW_REPORT, type BugDraft, type BugDraftText, type BugList, type BugStatus, type BugTicket } from '../bug-reports/wire'

const BASE = '/api/v1/admin/bug-reports'

const call = async <T>(path: string, init?: MossRequestInit): Promise<T> => (await requestWithStatus<T>(BASE + path, init)).data

// --- drafts ---

/** How long to wait for the saved draft before the form opens with what this browser holds. */
const DRAFT_TIMEOUT_MS = 8000

type DraftAnswer = { draft: BugDraft | null }

export const readDraft = (slot: string) => call<DraftAnswer>(`/drafts/${slot}`, { timeoutMs: DRAFT_TIMEOUT_MS }).then((a) => a.draft)

/** `leaving`: the page is going away, and the browser finishes the save without it. */
export const saveDraft = (slot: string, body: BugDraftText, leaving = false) =>
  call<DraftAnswer>(`/drafts/${slot}`, { method: 'PUT', body, keepalive: leaving }).then((a) => a.draft)

export const removeDraftImage = (slot: string, name: string) => call<DraftAnswer>(`/drafts/${slot}/images/${name}`, { method: 'DELETE' })

export const draftImageUrl = (slot: string, name: string) => `${getConfig().apiBase}${BASE}/drafts/${slot}/images/${name}`
export const ticketImageUrl = (id: string, name: string) => `${getConfig().apiBase}${BASE}/${id}/images/${name}`

/** Adds an image to a draft; the body is the file itself. `fetch` does not tell how much of a body is sent, so this is an
    XMLHttpRequest. Answers the image's name. */
export function uploadDraftImage(slot: string, file: Blob, onProgress: (share: number) => void): Promise<string> {
  const path = `${BASE}/drafts/${slot}/images`
  const info = requestInfo('POST', path)
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest()
    request.open('POST', getConfig().apiBase + path)
    request.setRequestHeader('Content-Type', file.type || 'application/octet-stream')
    request.upload.onprogress = (event) => { if (event.lengthComputable) onProgress(event.loaded / event.total) }
    request.onerror = () => reject(new NetworkError("Can't reach the server.", undefined, info))
    request.onload = () => {
      let answer: unknown
      try { answer = JSON.parse(request.responseText) } catch { /* a proxy's page */ }
      if (request.status === 201) resolve((answer as { image: string }).image)
      else reject(errorFromResponse(new Response(null, { status: request.status >= 400 ? request.status : 502 }), answer, info))
    }
    request.send(file)
  })
}

/** Makes a ticket of the draft `draft`, or a message of the ticket `slot`. A draft that was sent already changes nothing
    and answers the same ticket. */
export const sendDraft = (slot: string, draft: string) =>
  call<BugTicket>(slot === NEW_REPORT ? '' : `/${slot}/messages`, { method: 'POST', body: { draft } })

const readTicket = (id: string) => call<BugTicket>(`/${id}`)

/** The ticket that the draft `draft` became, or null when it was not sent. */
export async function findSent(slot: string, draft: string): Promise<BugTicket | null> {
  try {
    const ticket = await readTicket(slot === NEW_REPORT ? draft : slot)
    return ticket.messages.some((message) => message.id === draft) ? ticket : null
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) return null
    throw error
  }
}

// --- tickets ---

const KEY = ['bug-reports']
const listKey = [...KEY, 'list']
const ticketKey = (id: string) => [...KEY, 'ticket', id]

export const useBugReports = (status: BugStatus) =>
  useQuery(queryOptions({ queryKey: [...listKey, status], queryFn: () => call<BugList>(`?status=${status}`), refetchInterval: POLL.idle }))

export const useBugReport = (id: string) =>
  useQuery(queryOptions({ queryKey: ticketKey(id), queryFn: () => readTicket(id), refetchInterval: POLL.idle }))

/** Puts a ticket that moss just answered on the screen. */
export function useKeepTicket() {
  const queries = useQueryClient()
  return (ticket: BugTicket) => {
    queries.setQueryData(ticketKey(ticket.id), ticket)
    void queries.invalidateQueries({ queryKey: listKey })
  }
}

export function useChangeBugReport() {
  const keep = useKeepTicket()
  return useMutation({
    mutationFn: ({ id, ...body }: { id: string; title?: string; status?: BugStatus }) => call<BugTicket>(`/${id}`, { method: 'PATCH', body }),
    onSuccess: keep,
  })
}

export function useDeleteBugReport() {
  const queries = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => call<void>(`/${id}`, { method: 'DELETE' }),
    onSuccess: () => queries.invalidateQueries({ queryKey: listKey }),
  })
}
