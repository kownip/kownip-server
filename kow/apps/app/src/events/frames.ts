// Frames of the moss event stream (`connectEvents`, schema `EventFrame`). The server sends them; the client sends nothing.
import type { components } from '@kow/shared'

export type EventFrame = components['schemas']['EventFrame']
export type ChangeKind = Extract<EventFrame, { t: 'change' }>['kind']

/** The kinds of change that make queries old (admin pages, the user's own requests, the titles on the viewer's pages, the user's calendar, and the Watch Party rooms they may join). */
export const QUERY_KINDS: readonly ChangeKind[] = ['job', 'grab', 'request', 'asked', 'library', 'calendar', 'watch_party']
/** Every kind that kow reads. `preference` is not a query: it makes kow read a preference document again (`preferences/follow/`).
    The spec also has `progress`, for clients on several devices; kow reads its progress again after its own saves. */
export const CHANGE_KINDS: readonly ChangeKind[] = [...QUERY_KINDS, 'preference']

const isKind = (value: unknown): value is ChangeKind => CHANGE_KINDS.includes(value as ChangeKind)

/** The frame in `text`, or null when it is not a frame of the spec. A frame that kow does not know is ignored, not an error. */
export function parseFrame(text: string): EventFrame | null {
  let raw: unknown
  try {
    raw = JSON.parse(text)
  } catch {
    return null
  }
  if (typeof raw !== 'object' || raw === null) return null
  const o = raw as Record<string, unknown>
  if (o.t === 'reset' && (o.reason === 'connected' || o.reason === 'overflow')) return { t: 'reset', reason: o.reason }
  if (o.t === 'change' && isKind(o.kind) && Array.isArray(o.ids) && o.ids.every((id): id is string => typeof id === 'string')) {
    return { t: 'change', kind: o.kind, ids: o.ids }
  }
  if (o.t === 'error' && o.code === 'unauthenticated') return { t: 'error', code: 'unauthenticated' }
  return null
}

/** Who hears a kind (the spec): `job` and `grab` reach administrators only; `request` also reaches the user who made it;
    `preference` and `calendar` reach the signed-in user only (an administrator hears their own account's); `library` and
    `asked` reach everyone who may see that library; `watch_party` reaches the users whose list of rooms changed. */
export const hearsKind = (kind: ChangeKind, isAdmin: boolean): boolean => isAdmin || (kind !== 'job' && kind !== 'grab')
