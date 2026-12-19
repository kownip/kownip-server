// The room: the people, what plays, and the queue at the foot. The same view in the phone's Watch Party drawer, in the player's
// dropdown on a wide window, and on the phone's Watch Party page.
import { useOpenItem, useRawPlay } from '../../player/context'
import { useCurrentWatchPartyRoom } from '../../queries/watchParty'
import { QueueBar } from '../desk/QueueBar'
import { noTitle, sameId } from '../roster'
import { RoomClock } from '../RoomClock'
import { useWatchParty } from '../useWatchParty'
import { useJoinNotice } from '../WatchPartyBridge'
import { RoomPeople } from './Members'
import { RoomNow } from './NowPlaying'

/** `drawer` and `page` are away from the player; `player` is the drawer over it, `menu` the dropdown in it. */
export type RoomPlace = 'drawer' | 'player' | 'menu' | 'page'

/** The page shows what plays first, the other places the people. Over a player that shows the room's title there is no Now
    Playing card: the queue starts with that title instead. `done` runs when the person goes to the player. */
export function RoomHome({ place, onInvite, done }: { place: RoomPlace; onInvite: () => void; done?: () => void }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const play = useRawPlay()
  const openItem = useOpenItem()
  const current = useCurrentWatchPartyRoom()
  const join = useJoinNotice()
  const empty = noTitle(room)
  const inPlayer = place === 'player' || place === 'menu'
  const watching = inPlayer && !empty && !join.notice && sameId(room.item_id, openItem)
  const open = () => { play({ id: String(room.item_id), title: current.data?.item?.title ?? '' }); done?.() }
  const now = watching ? null : place === 'menu' && empty ? (
    // The dropdown has no free space to fill with the empty note.
    watchParty.stoppedBy && <p className="wp-note-small wp-home-stopped" role="status">{watchParty.stoppedBy} stopped the video</p>
  ) : (
    <div className="wp-home-now" data-empty={empty || undefined}>
      <RoomNow onOpen={empty || inPlayer || join.notice ? undefined : open} />
      {!empty && join.notice && <button type="button" className="btn primary wp-home-join" onClick={() => { join.join(); done?.() }}>Join</button>}
    </div>
  )
  return (
    <div className="wp-home" data-place={place}>
      {place === 'page' && now}
      <RoomPeople onInvite={onInvite} />
      {place !== 'page' && now}
      <RoomClock place="menu" />
      <QueueBar now={watching} />
    </div>
  )
}
