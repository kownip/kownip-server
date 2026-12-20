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

/** On a phone what plays is the first card of the queue, and the card opens the player. Only the player's dropdown has a Now
    Playing card, while the player shows another title. `done` runs when the person goes to the player. */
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
  const phone = place !== 'menu'
  const now = (phone ? !empty : watching) ? null : !phone && empty ? (
    // The dropdown has no free space to fill with the empty note.
    watchParty.stoppedBy && <p className="wp-note-small wp-home-stopped" role="status">{watchParty.stoppedBy} stopped the video</p>
  ) : (
    <div className="wp-home-now" data-empty={empty || undefined}>
      <RoomNow />
      {!empty && join.notice && <button type="button" className="btn primary wp-home-join" onClick={() => { join.join(); done?.() }}>Join</button>}
    </div>
  )
  return (
    <div className="wp-home" data-place={place}>
      {place === 'page' && now}
      <RoomPeople onInvite={onInvite} />
      {place !== 'page' && now}
      <RoomClock place="menu" />
      {phone ? <QueueBar now compact onOpen={join.notice || inPlayer ? undefined : open} onJoin={join.notice ? () => { join.join(); done?.() } : undefined} />
        : <QueueBar now={watching} />}
    </div>
  )
}
