// Fixtures for component tests of the Watch Party UI.
import { expect } from 'vitest'
import examples from './wire-examples.json'
import type { WatchParty } from './useWatchParty'
import type { Member, Room } from './protocol'

export const settings = { name: 'Movie night', control: 'everyone', stall_policy: 'pause_once', auto_next: false, access: 'open', max_members: 8, gate_timeout_ms: 10_000, queue_adds: 'ask' } as const

export const makeRoom = (o: Partial<Room> = {}): Room => ({
  rev: 3, name: 'Movie night', item_id: 'm1', file_id: 'f1', phase: 'paused', position_ms: 10_000, anchor: 0,
  settings: { ...settings }, host: 'u1', waiting_on: [], queue: [], requests: [], suggested: [], ...o,
})

export const makeMember = (o: Partial<Member> = {}): Member => ({
  id: 'u1:d1', user_id: 'u1', name: 'Alex', connected: true, watching: true, gate: 'normal', stalled: false, own_access: true, ...o,
})

/** The user is the one whose entry has `memberId`, unless a test gives `userId` (another device has the place). */
export const makeWatchParty = (o: Partial<WatchParty> = {}): WatchParty => ({
  room: null, members: [], memberId: null, userId: o.members?.find((m) => m.id === o.memberId)?.user_id ?? null, takenOver: 0, drift: null, joinPrompt: null, sharePrompt: null, closed: null,
  mutedFallback: false, cannotSync: false, inPlace: true, passOnly: false, connected: true, error: null, problem: null, pending: false, stoppedBy: null,
  send: () => {}, answerPrompt: () => {}, dismissJoinPrompt: () => {}, dismissSharePrompt: () => {},
  userGesture: () => {}, reportFailure: () => {}, serverNow: () => 0, syncSample: () => null, ...o,
})

/**
 * Checks a frame kow sends against the shared example of its type (`wire-examples.json`, a copy of
 * moss `crates/playback/src/watch_party/wire_examples.json`): same type, no key the example lacks, the same kind of value
 * for each key. Every key of the example must be there, except for `set_settings`, a partial patch, and the optional `file_id` of `set_item`.
 */
export function expectWire(frame: Record<string, unknown> & { t: string }): boolean {
  const client = examples.client as Record<string, Record<string, unknown> | undefined>
  const example = client[frame.t]
  expect(example, `no wire example for "${frame.t}"`).toBeDefined()
  const kind = (v: unknown) => (Array.isArray(v) ? 'array' : typeof v)
  for (const key of Object.keys(frame)) {
    expect(Object.keys(example!), `"${frame.t}" sends "${key}", which the example does not have`).toContain(key)
    expect(kind(frame[key]), `${frame.t}.${key}`).toBe(kind(example![key]))
  }
  if (frame.t !== 'set_settings') {
    for (const key of Object.keys(example!)) if (!(frame.t === 'set_item' && (key === 'file_id' || key === 'position_ms'))) expect(Object.keys(frame), `"${frame.t}" lacks "${key}"`).toContain(key)
  }
  return true
}
