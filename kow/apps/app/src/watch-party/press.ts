// The person's last Play or Pause, until the room has answered it. It counts at once on this device. When the line to
// the room was gone, the room hears it once after the return, unless somebody else has changed the room meanwhile.
import { READY_TOL } from './controller'
import type { Id, Room } from './protocol'
import { sameId } from './roster'

export interface Press {
  play: boolean
  /** The room as the person saw it. */
  seen: Room
  /** It went out on a line that was open. False: it waits for the return. */
  sent: boolean
  /** The place of the player went out before it. */
  placed: boolean
  /** Where the player is, in ms. */
  at: number | null
}

/** The room plays, or starts as soon as everybody is ready. */
export const wantsPlay = (room: Room): boolean => room.phase === 'playing' || (room.phase === 'waiting' && room.resume === true)

/** The film ran on, or stood, as if nothing had happened. The `rev` also counts what is no change of the film: the host's
    role goes to somebody else while the host has no line, and comes back. */
const untouched = (seen: Room, next: Room): boolean => {
  if (next.phase !== seen.phase || (next.changed_by_device !== undefined && !sameId(next.changed_by_device, seen.changed_by_device))) return false
  const start = (room: Room) => room.position_ms - (room.phase === 'playing' ? room.anchor : 0)
  return Math.abs(start(next) - start(seen)) <= READY_TOL
}

/** False when the room does it already, or when somebody else has changed the film since. A change of the room itself
    names nobody and counts one up, such as the pause of a room whose only watcher stayed away. After two changes nobody
    can tell whether a person was the first. */
export function stillCounts({ play, seen }: Press, next: Room, me: Id | null): boolean {
  if (!sameId(next.item_id, seen.item_id) || wantsPlay(next) === play) return false
  if (next.rev === seen.rev || untouched(seen, next)) return true
  const nobodyElse = next.changed_by === undefined || sameId(next.changed_by_device, me)
  return next.rev === seen.rev + 1 && nobodyElse && next.phase !== 'ended'
}
