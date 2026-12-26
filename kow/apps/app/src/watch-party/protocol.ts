// Wire types for the Watch Party socket (docs/watch-party.md, section 4.1).
// Times are epoch ms of the moss clock. Positions are ms.

import type { PlaybackEngine } from '../player/engine'

/** moss sends ids as strings (the spec). Numbers stay allowed so a fixture can use them. */
export type Id = string | number

/** `idle`: the room has no title yet. */
export type Phase = 'idle' | 'paused' | 'playing' | 'waiting' | 'ended'
export type GateState = 'normal' | 'joining' | 'catch_up'

export interface Settings {
  name: string
  control: 'everyone' | 'host'
  stall_policy: 'pause_once' | 'never' | 'always'
  auto_next: boolean
  access: 'open' | 'closed' | 'hidden'
  max_members: number
  gate_timeout_ms: number
  /** Who may add titles to the queue: the host only, members ask the host, or every member. */
  queue_adds: QueueAdds
}

export type QueueAdds = 'host' | 'ask' | 'anyone'
export type SuggestReason = 'next_episode' | 'next_in_collection' | 'continue_watching' | 'room_history' | 'latest_added' | 'same_genre' | 'latest_added_any' | 'pick'

/** A queued title. `added_by` is a user id. */
export interface QueueEntry { id: number; item_id: Id; added_by: Id }
/** A member's open request to queue a title. `by` is a user id. */
export interface QueueRequest { id: number; item_id: Id; by: Id }
/** A title the room plays when the queue is empty. */
export interface Suggested { item_id: Id; reason: SuggestReason }

export interface Room {
  rev: number
  name: string
  /** Null while the room has no title. */
  item_id: Id | null
  file_id: Id | null
  phase: Phase
  resume?: boolean
  deadline?: number
  position_ms: number
  anchor: number
  settings: Settings
  host: Id
  /** A user id, as `host`. */
  acting_host?: Id
  /** The user ids a gate waits for. */
  waiting_on: Id[]
  /** Only while the first title waits until everybody is ready: the user ids that are. `waiting_on` has the others. */
  starting?: { ready: Id[] }
  /** The user whose command made the last playback change; absent for an automatic change. */
  changed_by?: Id
  /** The member id of the device that sent it: this page knows its own command by it. */
  changed_by_device?: Id
  up_next?: { item_id: Id; at?: number }
  /** The queued titles, in play order. */
  queue: QueueEntry[]
  /** Open requests to queue a title. */
  requests: QueueRequest[]
  /** Up to five titles that play after the queue; none is queued. */
  suggested: Suggested[]
}

/** A person in the room. A person has one entry, whatever pages and devices they have open. */
export interface Member {
  /** The member id of the device that stands for the person: the one that watches, else the one they used last. It is
      this page's own (`memberId`) only when this page has the place. */
  id: Id
  user_id: Id
  name: string
  connected: boolean
  gate: GateState
  stalled: boolean
  own_access: boolean
  cant_play?: string
  /** The device shows the room's player. A device counts as not watching until it sends `here`. */
  watching: boolean
}

/**
 * The first frame. `engine` is for telemetry only: the player's engine, 'hls.js' or 'native'.
 * `rate` is false for both: the driver does not change the playback rate.
 */
export function helloFrame(deviceId: string, engine: PlaybackEngine): Extract<ClientMsg, { t: 'hello' }> {
  return { t: 'hello', device_id: deviceId, caps: { rate: false }, engine: engine === 'hlsjs' ? 'hls.js' : 'native' }
}

export type ClientMsg =
  | { t: 'hello'; device_id: string; caps: { rate: boolean }; engine: string }
  | { t: 'ping'; c0: number }
  | { t: 'play'; seen_rev: number }
  | { t: 'pause'; seen_rev: number }
  | { t: 'seek'; position_ms: number }
  | { t: 'ready'; rev: number; position_ms: number }
  | { t: 'buffering'; position_ms: number }
  | { t: 'buffered'; position_ms: number }
  | { t: 'in_sync'; position_ms: number; at: number }
  | { t: 'restarting' }
  | { t: 'cant_play'; reason: string }
  | { t: 'rejoin_gate' }
  | { t: 'end' }
  | { t: 'report'; position_ms: number; at: number }
  | { t: 'wait_for'; user_id: Id }
  | { t: 'resume_now' }
  | { t: 'next_now' }
  | { t: 'cancel_next' }
  | { t: 'set_item'; item_id: Id; file_id?: Id; position_ms?: number }
  | { t: 'queue_add'; item_id: Id; at: 'next' | 'end' }
  | { t: 'queue_request'; item_id: Id }
  | { t: 'request_answer'; id: number; accept: boolean }
  | { t: 'queue_remove'; id: number }
  | { t: 'queue_move'; id: number; to: number }
  | { t: 'next_decision'; choice: 'share' | 'without' | 'stop' }
  | { t: 'share'; user_ids: Id[] }
  | { t: 'share_decision'; user_id: Id; allow: boolean }
  | { t: 'invite'; user_ids: Id[] }
  | { t: 'uninvite'; user_id: Id }
  | { t: 'kick'; user_id: Id }
  | { t: 'transfer'; user_id: Id }
  | { t: 'transfer_acting'; user_id: Id }
  | { t: 'leave' }
  | { t: 'clear_item' } // host or acting host: the room goes idle, with no title
  | { t: 'away' } // this device does not show the room's player
  /** This device shows the room's player. A person watches on one device: the last `here` gets the place. With `auto` the
      player opened without the person, and it does not take the place from a device that watches. */
  | { t: 'here'; auto: boolean }
  | ({ t: 'set_settings' } & Partial<Settings>)

export type ServerMsg =
  | { t: 'welcome'; member_id: Id; user_id: Id; server_now: number; room: Room }
  | { t: 'pong'; c0: number; s1: number; s2: number }
  | { t: 'state'; room: Room }
  | { t: 'members'; members: Member[] }
  | { t: 'resync' }
  | { t: 'error'; code: string }
  | { t: 'join_prompt'; user_ids: Id[] } // an empty list withdraws the prompt
  | { t: 'taken_over' } // another device of this user watches: this one stops its player
  | {
      t: 'share_prompt'
      kind: 'join' | 'next' | 'item'
      users: { user_id: Id; name: string }[]
      item_id: Id
      shareable: boolean
    }
  | { t: 'pending'; reason: string }
  | { t: 'removed'; reason: string }
  | { t: 'ended'; reason: string }

type Obj = Record<string, unknown>

const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)
const isNum = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const isStr = (v: unknown): v is string => typeof v === 'string'
const isId = (v: unknown): v is Id => isStr(v) || isNum(v)
const PHASES = ['idle', 'paused', 'playing', 'waiting', 'ended']
const GATES = ['normal', 'joining', 'catch_up']

function isRoom(v: unknown): v is Room {
  if (!isObj(v)) return false
  return (
    isNum(v.rev) &&
    isNum(v.position_ms) &&
    isNum(v.anchor) &&
    isStr(v.phase) &&
    PHASES.includes(v.phase) &&
    isObj(v.settings) &&
    Array.isArray(v.waiting_on) &&
    (v.starting === undefined || (isObj(v.starting) && Array.isArray(v.starting.ready) && v.starting.ready.every(isId))) &&
    Array.isArray(v.queue) &&
    Array.isArray(v.requests) &&
    Array.isArray(v.suggested) &&
    (v.changed_by === undefined || isId(v.changed_by)) &&
    (v.changed_by_device === undefined || isId(v.changed_by_device))
  )
}

function isMember(v: unknown): v is Member {
  return isObj(v) && isId(v.id) && isId(v.user_id) && isStr(v.gate) && GATES.includes(v.gate) && typeof v.watching === 'boolean'
}

const isShareUser = (u: unknown): u is { user_id: Id; name: string } => isObj(u) && isId(u.user_id) && isStr(u.name)

// Returns null for unknown or malformed text. Never throws.
export function parseServer(text: string): ServerMsg | null {
  let m: unknown
  try {
    m = JSON.parse(text)
  } catch {
    return null
  }
  if (!isObj(m) || !isStr(m.t)) return null
  switch (m.t) {
    case 'welcome':
      return isId(m.member_id) && isId(m.user_id) && isNum(m.server_now) && isRoom(m.room)
        ? { t: 'welcome', member_id: m.member_id, user_id: m.user_id, server_now: m.server_now, room: m.room }
        : null
    case 'pong':
      return isNum(m.c0) && isNum(m.s1) && isNum(m.s2) ? { t: 'pong', c0: m.c0, s1: m.s1, s2: m.s2 } : null
    case 'state':
      return isRoom(m.room) ? { t: 'state', room: m.room } : null
    case 'members':
      return Array.isArray(m.members) && m.members.every(isMember) ? { t: 'members', members: m.members } : null
    case 'resync':
    case 'taken_over':
      return { t: m.t }
    case 'error':
      return isStr(m.code) ? { t: 'error', code: m.code } : null
    case 'join_prompt':
      return Array.isArray(m.user_ids) && m.user_ids.every(isId) ? { t: 'join_prompt', user_ids: m.user_ids } : null
    case 'share_prompt':
      return (m.kind === 'join' || m.kind === 'next' || m.kind === 'item') &&
        Array.isArray(m.users) &&
        m.users.every(isShareUser) &&
        isId(m.item_id) &&
        typeof m.shareable === 'boolean'
        ? { t: 'share_prompt', kind: m.kind, users: m.users, item_id: m.item_id, shareable: m.shareable }
        : null
    case 'pending':
    case 'removed':
    case 'ended':
      return isStr(m.reason) ? { t: m.t, reason: m.reason } : null
    default:
      return null
  }
}
