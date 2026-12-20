// Tells the room whether this device shows the room's player: `here` and `away`. moss counts a device as not watching
// until it sends `here`. A device that does not watch never holds up a gate.
import { useEffect, useRef } from 'react'
import { findMe, isHostLike, sameId } from './roster'
import { useWatchParty } from './useWatchParty'

/** Call in the player of `itemId`.
    - The room's own title: `here` when the player attaches, again after each reconnect. A person watches on one
      device, the last one that says `here`. So only the first `here` for a title may take the place, and only when this
      device's own Play set it, or the person opened it here while the room had it (`asked`). Every other one is `auto`.
    - Another title (the member's own), or the room's title in a player the room does not drive (`driven` false: a
      room the page entered by itself, before the person joins): `away`.
    - When the player of the room's title closes (Stop, Escape, Back, the mini player's Close): `away`. The host or
      acting host sends `clear_item` instead, and the room goes idle for everyone. But not when the player closes
      because another device has the place now: the person still watches there.
    - A room that moves to a new title sends nothing here: the player of the new title sends `here`.
    Minimize does not close the player, so it sends nothing. */
export function useRoomPresence(itemId: string, driven = true, asked = false): void {
  const watchParty = useWatchParty()
  const latest = useRef(watchParty)
  const person = useRef(asked)
  useEffect(() => { latest.current = watchParty; person.current = asked })
  const attached = useRef(false)
  // This player said `here` for the room's title as it is now. A room that ends or moves on makes the next one a first.
  const said = useRef(false)
  // The room had another title while this player was open: the person did not open it for the room.
  const other = useRef(false)
  // The take-overs this page had at its last `here`: one more at the close means that the place is gone.
  const takenBefore = useRef(0)
  // React's strict mode closes and opens an effect once in development: a close is sent only if no open follows it.
  const closing = useRef(0)
  const inRoom = !!watchParty?.room
  const mine = inRoom && driven && sameId(watchParty.room!.item_id, itemId)
  const connected = !!watchParty?.connected

  useEffect(() => {
    const l = latest.current
    if (!l || !connected) return // a reconnect is not a new title
    if (mine) {
      const own = (person.current && !other.current) || sameId(l.room!.changed_by_device, l.memberId)
      l.send({ t: 'here', auto: said.current || !own })
      said.current = attached.current = true
      takenBefore.current = l.takenOver
      return
    }
    said.current = false
    other.current = !!l.room && !sameId(l.room.item_id, itemId)
    if (l.room && !attached.current) l.send({ t: 'away' })
  }, [inRoom, mine, connected, itemId])

  useEffect(() => {
    window.clearTimeout(closing.current)
    return () => {
      const l = latest.current
      if (!attached.current || !l?.room) return
      const room = l.room
      let msg: { t: 'clear_item' } | { t: 'away' } | null = null
      if (l.takenOver !== takenBefore.current) msg = { t: 'away' }
      else if (sameId(room.item_id, itemId)) msg = isHostLike(room, findMe(l)) ? { t: 'clear_item' } : { t: 'away' }
      else if (room.item_id === null) msg = { t: 'away' } // the room went idle and closed this player
      if (msg) {
        const send = l.send
        const frame = msg
        closing.current = window.setTimeout(() => send(frame), 0)
      }
    }
  }, [itemId])
}
