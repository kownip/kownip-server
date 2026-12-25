/* Pure logic for the Apps page: the form draft, the checks that repeat moss's, the lifetimes and the refusals. */
import { ApiError, describeError } from '@kow/shared'
import type { OIDCClient, OIDCClientInput } from '../api/queries/oidc'

export const ACCESS_MIN = 60
export const ACCESS_MAX = 86_400
export const REFRESH_MIN = 3_600
export const REFRESH_MAX = 31_536_000
export const ACCESS_DEFAULT = 3_600
export const REFRESH_DEFAULT = 2_592_000
export const MAX_URIS = 20

export type TtlUnit = 'minutes' | 'hours' | 'days'
export const TTL_UNITS: TtlUnit[] = ['minutes', 'hours', 'days']
const UNIT_SECONDS: Record<TtlUnit, number> = { minutes: 60, hours: 3600, days: 86_400 }

export interface Ttl { amount: string; unit: TtlUnit }

/** The largest unit that divides the seconds evenly. */
export function ttlOf(seconds: number): Ttl {
  for (const unit of ['days', 'hours', 'minutes'] as const) {
    if (seconds >= UNIT_SECONDS[unit] && seconds % UNIT_SECONDS[unit] === 0) return { amount: String(seconds / UNIT_SECONDS[unit]), unit }
  }
  return { amount: String(Math.max(1, Math.round(seconds / 60))), unit: 'minutes' }
}

/** Seconds for what was typed, or undefined when it is not a whole number above zero. */
export function ttlSeconds(ttl: Ttl): number | undefined {
  const text = ttl.amount.trim()
  if (!/^\d+$/.test(text)) return undefined
  const n = Number(text)
  return n > 0 ? n * UNIT_SECONDS[ttl.unit] : undefined
}

export const ttlText = (seconds: number) => {
  const { amount, unit } = ttlOf(seconds)
  return `${amount} ${Number(amount) === 1 ? unit.slice(0, -1) : unit}`
}

export type FieldName =
  | 'name'
  | 'redirect_uris'
  | 'post_logout_redirect_uris'
  | 'access_token_ttl_s'
  | 'refresh_token_ttl_s'

const FIELDS: FieldName[] = ['name', 'redirect_uris', 'post_logout_redirect_uris', 'access_token_ttl_s', 'refresh_token_ttl_s']

export interface Draft {
  name: string
  /** One address per line. */
  redirects: string
  logouts: string
  isPublic: boolean
  requirePkce: boolean
  skipConsent: boolean
  allowHttp: boolean
  access: Ttl
  refresh: Ttl
}

export function draftOf(client?: OIDCClient): Draft {
  return {
    name: client?.name ?? '',
    redirects: (client?.redirect_uris ?? []).join('\n'),
    logouts: (client?.post_logout_redirect_uris ?? []).join('\n'),
    isPublic: client?.is_public ?? false,
    requirePkce: client?.require_pkce ?? true,
    skipConsent: client?.skip_consent ?? false,
    allowHttp: client?.allow_http_redirects ?? false,
    access: ttlOf(client?.access_token_ttl_s ?? ACCESS_DEFAULT),
    refresh: ttlOf(client?.refresh_token_ttl_s ?? REFRESH_DEFAULT),
  }
}

export const lines = (text: string) => text.split('\n').map((l) => l.trim()).filter(Boolean)

export interface Refusal { field?: FieldName; text: string }

const bounds = (min: number, max: number) => `Use a time from ${ttlText(min)} to ${ttlText(max)}.`

/** Checks first, so a typo costs no request. Returns the body, or the first refusal. */
export function inputOf(draft: Draft): { input: OIDCClientInput } | { refusal: Refusal } {
  const name = draft.name.trim()
  if (!name) return { refusal: { field: 'name', text: 'Give the app a name.' } }
  const redirects = lines(draft.redirects)
  if (redirects.length === 0) return { refusal: { field: 'redirect_uris', text: 'Add at least one redirect address.' } }
  if (redirects.length > MAX_URIS) return { refusal: { field: 'redirect_uris', text: `Use ${MAX_URIS} addresses or fewer.` } }
  const logouts = lines(draft.logouts)
  if (logouts.length > MAX_URIS) return { refusal: { field: 'post_logout_redirect_uris', text: `Use ${MAX_URIS} addresses or fewer.` } }
  const access = ttlSeconds(draft.access)
  if (access === undefined || access < ACCESS_MIN || access > ACCESS_MAX) {
    return { refusal: { field: 'access_token_ttl_s', text: bounds(ACCESS_MIN, ACCESS_MAX) } }
  }
  const refresh = ttlSeconds(draft.refresh)
  if (refresh === undefined || refresh < REFRESH_MIN || refresh > REFRESH_MAX) {
    return { refusal: { field: 'refresh_token_ttl_s', text: bounds(REFRESH_MIN, REFRESH_MAX) } }
  }
  return {
    input: {
      name,
      redirect_uris: redirects,
      post_logout_redirect_uris: logouts,
      is_public: draft.isPublic,
      require_pkce: draft.isPublic ? true : draft.requirePkce,
      skip_consent: draft.skipConsent,
      allow_http_redirects: draft.allowHttp,
      access_token_ttl_s: access,
      refresh_token_ttl_s: refresh,
    },
  }
}

function fieldOf(details: unknown): FieldName | undefined {
  if (typeof details !== 'object' || details === null) return undefined
  const field = (details as { field?: unknown }).field
  return FIELDS.find((f) => f === field)
}

/** Branch on `error.code`; the message of `invalid_client_field` says why, so it is shown beside the field it names. */
export function refusalFor(error: unknown): Refusal {
  if (!(error instanceof ApiError)) return { text: describeError(error, '').message }
  switch (error.code) {
    case 'invalid_client_field':
      return { field: fieldOf(error.details), text: error.message }
    case 'invalid_ttl':
      return { field: fieldOf(error.details), text: error.message }
    case 'forbidden':
      return { text: 'Only admins can change apps.' }
    case 'unauthenticated':
      return { text: 'Your session ended. Sign in again.' }
    default:
      return { text: describeError(error, '').message }
  }
}

/** The refusals for the secrets calls, in plain words. */
export function secretRefusal(error: unknown): string {
  if (error instanceof ApiError && error.code === 'too_many_secrets') return 'This app has the most secrets it can have (20). Delete one you no longer use.'
  if (error instanceof ApiError && error.code === 'client_is_public') return 'A public app has no secret.'
  return describeError(error, '').message
}

/** Claims as rows: a value that is not text is written as JSON. */
export function claimRows(claims: Record<string, unknown>): { key: string; value: string }[] {
  return Object.entries(claims).map(([key, value]) => ({ key, value: typeof value === 'string' ? value : JSON.stringify(value) }))
}

export type SortKey = 'name' | 'type' | 'created'
export const DEFAULT_SORT = { key: 'name' as SortKey, dir: 'asc' as const }

export function sortValue(client: OIDCClient, key: SortKey): number | string {
  switch (key) {
    case 'name': return client.name.toLowerCase()
    case 'type': return client.is_public ? 0 : 1
    case 'created': return client.created_at
  }
}
