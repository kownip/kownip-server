// Test-only: moss's bug report routes as a small stand-in, for `fetch` and for the upload's XMLHttpRequest.
import { vi } from 'vitest'
import { NO_CONTEXT, type BugDraft, type BugTicket } from './wire'

const BASE = '/api/v1/admin/bug-reports'
export const ADMIN = { id: 'u1', username: 'ann', display_name: 'Ann', is_admin: true }
const ANN = { id: 'u1', name: 'Ann' }
const AT = '2026-12-19T10:00:00Z'

export const ticket = (id: string, number: number, change: Partial<BugTicket> = {}): BugTicket => ({
  id, number, title: `Bug ${number}`, status: 'open', created_at: AT, updated_at: AT, reporter: ANN,
  context: { page: '/title/7', version: '0.1', window: '1440×900', browser: 'Mozilla/5.0 Chrome/143.0 Safari/537.36' },
  messages: [{ id: `${id}-m`, author: ANN, at: AT, text: `Text of ${number}`, images: [] }], ...change,
})

export function bugServer(user: object = ADMIN) {
  const server = {
    tickets: [] as BugTicket[],
    drafts: new Map<string, BugDraft>(),
    /** The server does not answer. */
    down: false,
    /** Answers about a saved draft wait for this. */
    slow: undefined as Promise<void> | undefined,
    /** It does the next request and the answer gets lost. */
    loseAnswer: false,
    /** Uploads wait until `arrive()`. */
    hold: false,
    arrive: [] as (() => void)[],
    /** What uploads answer in place of 201. */
    refuse: undefined as { status: number; code: string } | undefined,
    calls: [] as { method: string; path: string; body?: unknown; keepalive?: boolean }[],
    sent: (method: string, path: string) => server.calls.filter((call) => call.method === method && call.path === path),
  }
  let made = 0
  const draftOf = (slot: string) => {
    let draft = server.drafts.get(slot)
    if (!draft) server.drafts.set(slot, (draft = { id: `draft${++made}`, text: '', images: [], context: NO_CONTEXT, editor: '', edited_at: 0 }))
    return draft
  }
  const keep = (slot: string, draft: BugDraft) => {
    if (!draft.text.trim() && draft.images.length === 0) { server.drafts.delete(slot); return null }
    server.drafts.set(slot, draft)
    return draft
  }
  const answer = (method: string, path: string, query: string, body: Record<string, unknown>): [number, unknown] => {
    const missing: [number, unknown] = [404, { error: { code: 'not_found', message: 'bug report not found' } }]
    if (path === '/api/v1/auth/me') return [200, user]
    if (path === '/api/v1/server') return [200, { version: '0.1', acquisition: false, signin: {} }]
    if (!path.startsWith(BASE)) return [404, { error: { code: 'not_found', message: 'x' } }]
    const [first, second, third, image] = path.slice(BASE.length + 1).split('/')
    if (first === 'drafts') {
      const slot = second!
      if (third === 'images') {
        const draft = draftOf(slot)
        return [200, { draft: keep(slot, { ...draft, images: draft.images.filter((name) => name !== image) }) }]
      }
      if (method === 'GET') return [200, { draft: server.drafts.get(slot) ?? null }]
      const old = draftOf(slot)
      if (old.editor === body.editor && old.edited_at > (body.edited_at as number)) return [200, { draft: old }]
      return [200, { draft: keep(slot, { ...old, ...body } as BugDraft) }]
    }
    if (!first && method === 'GET') {
      const status = new URLSearchParams(query).get('status')
      const items = server.tickets.filter((it) => it.status === status).map((it) => ({ ...it, messages: it.messages.length, image: it.messages.flatMap((m) => m.images)[0] ?? null }))
      const open = server.tickets.filter((it) => it.status === 'open').length
      return [200, { items, open, done: server.tickets.length - open }]
    }
    const slot = first || 'new'
    const found = server.tickets.find((it) => it.id === (first || body.draft) || it.messages.some((m) => m.id === body.draft))
    if (method === 'POST') {
      if (found?.messages.some((message) => message.id === body.draft)) return [200, found]
      const draft = server.drafts.get(slot)
      if (draft?.id !== body.draft || (first && !found)) return missing
      server.drafts.delete(slot)
      const message = { id: draft!.id, author: ANN, at: AT, text: draft!.text, images: draft!.images }
      if (found) { found.messages.push(message); return [200, found] }
      const added = ticket(draft!.id, server.tickets.length + 1, { title: draft!.text || 'Screenshot', context: draft!.context, messages: [message] })
      server.tickets.push(added)
      return [201, added]
    }
    if (!found) return missing
    if (method === 'PATCH') Object.assign(found, body)
    if (method === 'DELETE') { server.tickets = server.tickets.filter((it) => it !== found); return [204, undefined] }
    return [200, found]
  }

  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    const [path = '', query = ''] = String(url).split('?')
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) as Record<string, unknown> : {}
    server.calls.push({ method, path: path.replace(BASE, ''), body, keepalive: init?.keepalive })
    if (server.down) throw new TypeError('offline')
    if (method === 'GET' && path.includes('/drafts/')) await server.slow
    const [status, data] = answer(method, path, query, body)
    if (server.loseAnswer && method === 'POST') { server.loseAnswer = false; throw new TypeError('connection lost') }
    return new Response(data === undefined ? null : JSON.stringify(data), { status })
  }))

  vi.stubGlobal('XMLHttpRequest', class {
    upload: { onprogress?: (event: object) => void } = {}
    onload?: () => void
    onerror?: () => void
    status = 0
    responseText = ''
    private slot = ''
    open(_method: string, url: string) { this.slot = url.split('/').at(-2)! }
    setRequestHeader() {}
    send(file: File) {
      server.calls.push({ method: 'POST', path: `/drafts/${this.slot}/images`, body: file.name })
      const end = () => {
        if (server.down) return this.onerror?.()
        if (server.refuse) {
          this.status = server.refuse.status
          this.responseText = JSON.stringify({ error: { code: server.refuse.code, message: 'no' } })
        } else {
          const draft = draftOf(this.slot)
          const image = `image${++made}.png`
          draft.images = [...draft.images, image]
          this.status = 201
          this.responseText = JSON.stringify({ image, draft })
        }
        this.onload?.()
      }
      this.upload.onprogress?.({ lengthComputable: true, loaded: 1, total: 2 })
      if (server.hold) server.arrive.push(end)
      else queueMicrotask(end)
    }
  })
  URL.createObjectURL = vi.fn(() => 'blob:shot')
  URL.revokeObjectURL = vi.fn()
  return server
}
