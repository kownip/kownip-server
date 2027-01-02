import { vi } from 'vitest'

/* A small stand-in for moss's `/api/v1/me/preferences/{key}`, for the tests of what follows the user. It keeps one
   document per key, refuses what moss refuses (a field the key does not name, a value outside its set, a wrong
   version), and records every request. */

const SCHEMES = ['moss', 'ocean', 'canyon', 'nebula', 'blossom']
const SIZES = ['compact', 'medium', 'large', 'x-large']
const ACTIONS = ['none', 'play', 'restart', 'watched', 'search']

const BADGES = ['resolution', 'hdr', 'audio', 'multi_audio', 'rating', 'content_rating', 'status', 'unwatched', 'new']

const named = (v: unknown, most: number) => typeof v === 'string' && v.length <= most && /^[A-Za-z0-9_-]+$/.test(v)
/** One widget of the admin Dashboard: an id, a size and, when it has one, its range. */
const isWidget = (v: unknown) => {
  if (typeof v !== 'object' || v === null) return false
  const { id, size, option, ...rest } = v as Record<string, unknown>
  return named(id, 32) && named(size, 32) && (option === undefined || named(option, 128)) && Object.keys(rest).length === 0
}

const isHomeRow = (v: unknown) => typeof v === 'string' && /^(row|collection|library):[A-Za-z0-9_-]{1,128}$/.test(v)

/** The fields each key names, and whether a value fits (the same limits as the spec). */
const SHAPES: Record<string, Record<string, (v: unknown) => boolean>> = {
  appearance: {
    scheme: (v) => SCHEMES.includes(v as string),
    cardSize: (v) => SIZES.includes(v as string),
    keyboardHelpButton: (v) => typeof v === 'boolean',
    keyboardTipsDisabled: (v) => typeof v === 'boolean',
  },
  browse: {
    pinnedLibraries: (v) => Array.isArray(v) && v.length <= 100 && v.every((id) => typeof id === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(id)),
    searchView: (v) => v === 'list' || v === 'cards',
  },
  'swipe-actions': Object.fromEntries(['leftShort', 'leftLong', 'rightShort', 'rightLong'].map((f) => [f, (v: unknown) => ACTIONS.includes(v as string)])),
  'recent-searches': {
    items: (v) => Array.isArray(v) && v.length <= 20 && v.every((q) => typeof q === 'string' && q.trim() !== '' && q.length <= 200),
  },
  'subtitle-style': {
    preset: (v) => typeof v === 'string' && v.length >= 1 && v.length <= 64,
    account: (v) => typeof v === 'object' && v !== null && !Array.isArray(v),
  },
  'admin-portal': {
    refreshSeconds: (v) => v === 0 || v === 5 || v === 15 || v === 60,
    showAdvancedSettings: (v) => typeof v === 'boolean',
    dashboard: (v) => Array.isArray(v) && v.length <= 60 && v.every(isWidget),
  },
  badges: {
    enabled: (v) => typeof v === 'boolean',
    show: (v) => Array.isArray(v) && new Set(v).size === v.length && v.every((id) => BADGES.includes(id as string)),
    corner: (v) => v === 'top-left' || v === 'top-right' || v === 'bottom-left',
    look: (v) => v === 'dark' || v === 'light' || v === 'accent',
    ratingIn: (v) => !!v && Object.entries(v).every(([place, on]) => (place === 'discover' || place === 'home') && typeof on === 'boolean'),
  },
  discover: {
    view: (v) => typeof v === 'string',
    pinned: (v) => Array.isArray(v) && v.length <= 20 && v.every((pin: { type: string; genre?: string }) => ['movies', 'shows'].includes(pin.type) && /^[a-z-]+$/.test(pin.genre ?? 'all')),
  },
  calendar: {
    enabled: (v) => typeof v === 'boolean',
    view: (v) => v === 'month' || v === 'week' || v === 'list',
    weekStart: (v) => v === 'auto' || v === 'sunday' || v === 'monday',
    specials: (v) => typeof v === 'boolean',
  },
  home: {
    heroBanner: (v) => typeof v === 'boolean',
    customOrder: (v) => Array.isArray(v) && v.length <= 200 && new Set(v).size === v.length && v.every(isHomeRow),
    shownRows: (v) => {
      if (typeof v !== 'object' || v === null || Array.isArray(v)) return false
      const rows = Object.entries(v)
      return rows.length <= 200 && rows.every(([id, on]) => isHomeRow(id) && typeof on === 'boolean')
    },
  },
}

export interface Request { method: string; key: string; body?: Record<string, unknown> }

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const failure = (status: number, code: string) => json({ error: { code, message: code } }, status)

export class FakeMoss {
  readonly docs = new Map<string, Record<string, unknown>>()
  readonly requests: Request[] = []
  /** A key whose next saves answer with this status instead. */
  readonly refuse = new Map<string, number>()
  /** Called when a document is saved (the real server then sends a `preference` event). */
  onSaved: (key: string) => void = () => {}
  /** Holds every read until `release` is called. */
  private hold: Promise<void> | null = null
  private releaseHold = () => {}

  readonly puts = (key?: string) => this.requests.filter((r) => r.method === 'PUT' && (key === undefined || r.key === key))
  readonly gets = (key?: string) => this.requests.filter((r) => r.method === 'GET' && (key === undefined || r.key === key))

  holdReads(): void {
    this.hold = new Promise<void>((resolve) => { this.releaseHold = resolve })
  }
  release(): void {
    this.releaseHold()
    this.hold = null
  }

  /** The `fetch` of the page. `other` answers what is not a preference. */
  fetch = vi.fn(async (url: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const path = String(url).split('?')[0] ?? ''
    const match = /\/api\/v1\/me\/preferences\/([^/]+)$/.exec(path)
    if (!match) return this.other(path)
    const key = decodeURIComponent(match[1]!)
    const method = init?.method ?? 'GET'
    if (method === 'GET') {
      this.requests.push({ method, key })
      if (this.hold) await this.hold
      const doc = this.docs.get(key)
      return doc ? json({ key, value: doc, updated_at: '2026-01-01T00:00:00Z' }) : failure(404, 'no_preference')
    }
    const value = (JSON.parse(String(init?.body)) as { value: Record<string, unknown> }).value
    this.requests.push({ method, key, body: value })
    const status = this.refuse.get(key)
    if (status) return failure(status, 'invalid_preference')
    const shape = SHAPES[key]
    if (!shape || value.version !== 1) return failure(400, 'invalid_preference')
    for (const [field, v] of Object.entries(value)) {
      if (field !== 'version' && !(shape[field]?.(v))) return failure(400, 'invalid_preference')
    }
    this.docs.set(key, value)
    this.onSaved(key)
    return json({ key, value, updated_at: '2026-01-01T00:00:00Z' })
  })

  other: (path: string) => Response | Promise<Response> = () => failure(404, 'not_found')
}
