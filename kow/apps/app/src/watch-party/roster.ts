// Pure reading of the room: who is who, and what each member's mark is.
import { stamp } from '../player/time'
import type { Id, Member, Room } from './protocol'
import type { WatchParty } from './useWatchParty'

export const sameId = (a: Id | null | undefined, b: Id | null | undefined): boolean => a != null && b != null && String(a) === String(b)

/** What of the room says who this page is. */
type Own = Pick<WatchParty, 'members' | 'userId'>

/** This person's entry. It is the same on every page and device they have open. */
export const findMe = (room: Own): Member | undefined => room.members.find((m) => sameId(m.user_id, room.userId))

/** This person watches the room on another page or device than this one. */
export function watchesElsewhere(room: Own & Pick<WatchParty, 'memberId'>): boolean {
  const me = findMe(room)
  return !!me?.watching && !sameId(me.id, room.memberId)
}

export const isHost = (room: Room, m: Member): boolean => sameId(m.user_id, room.host)
export const isActing = (room: Room, m: Member): boolean => sameId(m.user_id, room.acting_host)
/** The host, or the member acting for them while they are away: who may change the room. */
export const isHostLike = (room: Room, m: Member | undefined): boolean => !!m && (isHost(room, m) || isActing(room, m))

export const hostOf = (room: Room, members: Member[]): Member | undefined => members.find((m) => isHost(room, m))

/** Who takes the host role if the host leaves, as moss picks them: the acting host, else the member with their own access to the
    title who joined first (the list is in join order), a connected one before the others. Nobody: the room closes. */
export function successor(room: Room, members: Member[], me: Member | undefined): Member | undefined {
  const others = members.filter((m) => !me || !sameId(m.user_id, me.user_id))
  const owners = others.filter((m) => m.own_access)
  return others.find((m) => isActing(room, m)) ?? owners.find((m) => m.connected) ?? owners[0]
}

/** For this member leaving the room: whether they are its host, and who becomes host then (none when they are not the host,
    or when nobody else can be: the room then closes). */
export function leaveHandover(room: Room, own: Own): { imHost: boolean; heir: Member | undefined } {
  const me = findMe(own)
  const imHost = !!me && isHost(room, me)
  return { imHost, heir: imHost ? successor(room, own.members, me) : undefined }
}

/** What kind of mark a member carries, most important first. `sync` is no mark. */
export type MarkKind = 'reconnecting' | 'offline' | 'cant_play' | 'idle' | 'joining' | 'catch_up' | 'waited' | 'behind' | 'ready' | 'not_ready' | 'sync'

/** `idle`: connected, but the device does not show the room's player (`watching: false`). The gate and stall marks
    apply only to a watching member. Before the first title starts, everybody who can play is `ready` or `not_ready`. */
export function markOf(m: Member, room: Room): MarkKind {
  if (!m.connected) return 'offline'
  if (m.cant_play) return 'cant_play'
  if (room.starting) return room.starting.ready.some((id) => sameId(id, m.user_id)) ? 'ready' : 'not_ready'
  if (!m.watching) return 'idle'
  if (room.phase === 'ended' || room.phase === 'idle') return m.stalled ? 'behind' : 'sync' // no gate runs without a title or after the end
  if (m.gate === 'joining') return 'joining'
  if (m.gate === 'catch_up') return 'catch_up'
  if (room.waiting_on.some((id) => sameId(id, m.user_id))) return 'waited'
  if (m.stalled) return 'behind'
  return 'sync'
}

/** The mark of a member as this page may say it. Without a connection the page does not know its own place in the room:
    moss sees this device as gone, and the last mark that came is old. */
export const shownMark = (m: Member, watchParty: Pick<WatchParty, 'room' | 'userId' | 'connected'>): MarkKind =>
  !watchParty.connected && sameId(m.user_id, watchParty.userId) ? 'reconnecting' : markOf(m, watchParty.room!)

/** The marks that ask for attention: the pill rings these avatars amber. */
export const needsAttention = (kind: MarkKind): boolean => kind === 'cant_play' || kind === 'waited' || kind === 'not_ready'

/** The room has no title yet. */
export const noTitle = (room: Room): boolean => room.item_id === null

export const MARK_LABEL: Record<MarkKind, string> = {
  reconnecting: 'Reconnecting…',
  offline: 'Offline',
  cant_play: "Can't Play",
  idle: 'Idle',
  joining: 'Catching Up',
  catch_up: 'On Their Own',
  waited: 'Being Waited for',
  behind: 'Behind',
  ready: 'Ready',
  not_ready: 'Not Ready',
  sync: 'In Sync',
}

/** The parts of a room title. moss writes an episode as "<series> S01E04 - <episode title>" (the title is optional). */
export interface TitleParts { show: string; season?: number; episode?: number; episodeTitle?: string }

export function titleParts(title: string): TitleParts {
  const m = /^(.*\S)\s+S(\d+)E(\d+)(?:\s+-\s+(.+))?$/.exec(title)
  if (!m) return { show: title }
  return { show: m[1]!, season: Number(m[2]), episode: Number(m[3]), episodeTitle: m[4] }
}

/** "SPY x FAMILY · S1 E4", or the movie's title. */
export function shortTitle(p: TitleParts): string {
  return p.season === undefined ? p.show : `${p.show} · S${p.season} E${p.episode}`
}

/** The room's position now, in seconds. */
export function positionNow(room: Room, serverNow: number): number {
  const ms = room.phase === 'playing' ? room.position_ms + Math.max(0, serverNow - room.anchor) : room.position_ms
  return ms / 1000
}

export function joinNames(names: string[]): string {
  if (names.length <= 1) return names[0] ?? ''
  if (names.length === 2) return `${names[0]} and ${names[1]}`
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`
}

/** The names of the people with these user ids. */
export const namesOf = (ids: Id[], members: Member[]): string[] =>
  ids.map((id) => members.find((m) => sameId(m.user_id, id))?.name).filter((n): n is string => !!n)

/** "Playing · 12:04", "Paused", "Waiting for Sam…". */
export function stateLine(room: Room, members: Member[], serverNow: number): string {
  if (room.phase === 'playing') return `Playing · ${stamp(positionNow(room, serverNow))}`
  if (room.phase === 'waiting') {
    const who = namesOf(room.waiting_on, members)
    return who.length ? `Waiting for ${joinNames(who)}…` : 'Waiting…'
  }
  if (room.phase === 'ended') return 'Ended'
  if (room.phase === 'idle') return 'Waiting for a title'
  return 'Paused'
}

/** What a member's Play of a title that is not the room's does: the host or acting host sends it now (`play`) or queues it,
    a member adds it (`add`, the room lets anyone add), asks the host (`ask`), or cannot (`none`, the host adds only). */
export type AddMode = 'host' | 'add' | 'ask' | 'none'

export function addMode(room: Room, me: Member | undefined): AddMode {
  if (isHostLike(room, me)) return 'host'
  const rule = room.settings.queue_adds
  return rule === 'anyone' ? 'add' : rule === 'ask' ? 'ask' : 'none'
}

/** True when this member may play, pause and seek. */
export function canControl(room: Room | null, me: Member | undefined): boolean {
  if (!room) return true
  return room.settings.control !== 'host' || isHostLike(room, me)
}

/** What a join error code means for the person. */
export function joinErrorText(code: string): string {
  switch (code) {
    case 'need_code': return 'This room needs a code.'
    case 'need_share': return 'The host did not share this title with you.'
    case 'removed': return 'The host removed you from this room. Ask the host to invite you again.'
    case 'full': return 'This room is full.'
    case 'refused': return 'You cannot join this room.'
    case 'rate_limited': return 'Too many tries. Wait a minute.'
    case 'not_found': return 'No room has that code.'
    case 'user_in_room': return 'You are already in a room. Leave it first.'
    default: return 'Could not join the room.'
  }
}

/** What an error that moss sends inside a room means for the person. Null for a code the UI does not show. */
export function roomErrorText(code: string): string | null {
  switch (code) {
    case 'no_title': return 'Choose a title first.'
    case 'no_file': return 'This title has no file to play.'
    case 'not_shareable': return 'This library cannot be shared.'
    case 'not_allowed': return 'Only the host can do this.'
    case 'already_queued': return 'This title is already in the queue.'
    case 'queue_full': return 'The queue is full.'
    case 'too_many_requests': return 'Too many requests. Wait for the host.'
    default: return null
  }
}

export interface Snapshot { members: Member[]; room: Room | null }

const nameOf = (members: Member[], id: Id | undefined): string | undefined => (id === undefined ? undefined : members.find((m) => sameId(m.user_id, id))?.name)

/** One line for the last playback change, naming who made it. Nothing for your own change; a change nobody made keeps a nameless line. */
function changeLine(prev: Room, next: Room, members: Member[], meId: Id | null): string | null {
  if (prev.rev === next.rev) return null
  const by = next.changed_by
  if (by !== undefined && sameId(by, meId)) return null
  const who = nameOf(members, by)
  if (!who && by !== undefined) return null
  if (String(prev.item_id) !== String(next.item_id)) {
    if (!who) return null
    if (prev.item_id === null) return `${who} chose a title`
    if (next.item_id === null) return `${who} stopped the video`
    return prev.up_next ? `${who} started the next episode` : `${who} changed the title`
  }
  if (prev.phase !== next.phase) {
    if (next.phase === 'paused') return who ? `${who} paused` : 'Paused'
    if (next.phase === 'waiting') return who ? `${who} made the room wait` : 'Waiting for the room'
    if (next.phase === 'playing' && prev.starting) return who ? `${who} started the video` : 'Playing'
    if (next.phase === 'playing') return who ? `${who} resumed` : prev.phase === 'waiting' ? 'Playing again' : 'Playing'
    return null
  }
  if (who) {
    const expected = prev.phase === 'playing' ? prev.position_ms + Math.max(0, next.anchor - prev.anchor) : prev.position_ms
    if (Math.abs(next.position_ms - expected) > 1000) return `${who} skipped to ${stamp(next.position_ms / 1000)}`
  }
  return null
}

/** Short lines for what changed between two states of the room, for the player's notices. `meId` is this user's id. */
export function diffNotices(prev: Snapshot, next: Snapshot, meId: Id | null): string[] {
  const out: string[] = []
  const had = (list: Member[], m: Member) => list.some((p) => sameId(p.user_id, m.user_id))
  const joined = next.members.filter((m) => !had(prev.members, m)).map((m) => m.name)
  const left = prev.members.filter((m) => !had(next.members, m)).map((m) => m.name)
  if (prev.members.length && joined.length) out.push(`${joinNames(joined)} joined`)
  if (left.length) out.push(`${joinNames(left)} left`)
  if (prev.room && next.room) {
    const line = changeLine(prev.room, next.room, next.members.length ? next.members : prev.members, meId)
    if (line) out.push(line)
  }
  return out
}

export type PromptKind = 'share' | 'join' | 'next' | 'catchup' | 'drift'

/** Which prompts wait, in the order they are shown: what needs a decision from the host first, the drift question last. */
export function promptQueue(l: { sharePrompt: unknown; joinPrompt: unknown; drift: number | null; upNext?: boolean; catchUp?: boolean }): PromptKind[] {
  const q: PromptKind[] = []
  if (l.sharePrompt) q.push('share')
  if (l.joinPrompt) q.push('join')
  if (l.upNext) q.push('next')
  if (l.catchUp) q.push('catchup')
  if (l.drift !== null) q.push('drift')
  return q
}

/** The members a `join_prompt` names, in list order. No one left (the prompt was withdrawn): null. */
export function resolveJoinPrompt(ids: Id[], members: Member[]): Member[] | null {
  const named = members.filter((m) => ids.some((id) => sameId(id, m.user_id)))
  return named.length > 0 ? named : null
}

/** Whole seconds left in the Up Next countdown, never below 0. Null when no countdown runs. */
export function upNextSeconds(room: Room, serverNow: number): number | null {
  const at = room.up_next?.at
  return at === undefined ? null : Math.max(0, Math.ceil((at - serverNow) / 1000))
}
