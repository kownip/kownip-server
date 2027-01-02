// The header menu on a wide window: information, and the way to the Watch Party page. It does no room work itself: Create room,
// Join, Invite, Leave and the room's settings are all on the page (`#/watch-party`). Not in a room: the rooms that are open.
// In a room: who is here (top right), the host, what plays (its poster opens the player) and who needs attention. Both end in one button to the page.
// The phone sheet and the player's menu keep the full views (Browse, the room view).
import { useNavigate } from 'react-router'
import { Avatar, ChevronIcon, PlayIcon } from '@kow/shared'
import { useWatchPartyList, useRoomItem, type WatchPartyListEntry } from '../../queries/watchParty'
import { useRawPlay } from '../../player/context'
import { stamp } from '../../player/time'
import { Still, useRoomTitle } from '../roomTitle'
import { findMe, hostOf, isHost, joinNames, markOf, MARK_LABEL, needsAttention, noTitle, positionNow, sameId, shortTitle, titleParts } from '../roster'
import { useWatchPartySession } from '../session'
import { useNoLibrary } from '../noTitleHint'
import { useWatchParty } from '../useWatchParty'
import { Farewell } from './Browse'
import { Head, Joining } from './sheetHead'
import { useServerNow } from './NowPlaying'

const SHOWN = 3

/** One open room, to read: its title's still, its name, what plays and how many are in it. */
function Row({ e }: { e: WatchPartyListEntry }) {
  const art = useRoomItem(e.item?.id ?? null, e.item?.kind, null).data
  const title = e.item ? shortTitle(titleParts(e.item.title)) : 'No Title Yet'
  return (
    <li className="wp-launch-row">
      <Still srcs={art?.stills} className="wp-launch-thumb" />
      <span className="wp-main"><b>{e.name}</b><span>{title} · {e.member_count} {e.member_count === 1 ? 'member' : 'members'}</span></span>
    </li>
  )
}

/** The one action of the menu: the Watch Party page. */
function OpenPage({ label, onClose }: { label: string; onClose: () => void }) {
  const navigate = useNavigate()
  return <button type="button" className="btn primary wp-launch-open" onClick={() => { void navigate('/watch-party'); onClose() }}><span>{label}</span><ChevronIcon /></button>
}

function Away({ onClose }: { onClose: () => void }) {
  const session = useWatchPartySession()
  const list = useWatchPartyList()
  const rooms = (list.data ?? []).filter((e) => !session.entered || !sameId(e.id, session.entered.id))
  return (
    <section className="wp-view wp-launch" aria-label="Watch Party">
      <Head title="Watch Party" />
      <Farewell />
      <h3 className="wp-launch-label">{rooms.length ? `Open Now · ${rooms.length}` : 'Open Now'}</h3>
      {rooms.length > 0 && (
        <ul className="wp-launch-list" aria-label="Open Rooms">
          {rooms.slice(0, SHOWN).map((e) => <Row key={e.id} e={e} />)}
          {rooms.length > SHOWN && <li className="wp-launch-rest">and {rooms.length - SHOWN} more</li>}
        </ul>
      )}
      {list.isSuccess && rooms.length === 0 && <p className="wp-launch-empty">No open rooms right now.</p>}
      {list.isError && <p className="wp-note" role="alert">Could not load the rooms.</p>}
      <OpenPage label="Open Watch Party" onClose={onClose} />
    </section>
  )
}

function InRoom({ onClose }: { onClose: () => void }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const title = useRoomTitle()
  const play = useRawPlay()
  const now = useServerNow()
  const me = findMe(watchParty)
  const host = hostOf(room, watchParty.members)
  const people = watchParty.members
  const needy = people.filter((m) => !sameId(m.user_id, watchParty.userId) && (needsAttention(markOf(m, room)) || markOf(m, room) === 'joining'))
  const length = title.info?.durationMs ? title.info.durationMs / 1000 : 0
  const at = Math.min(positionNow(room, now), length || Infinity)
  const playing = room.phase === 'playing'
  const empty = noTitle(room)
  const noLibrary = useNoLibrary()
  // "Jo is catching up", "Jo can't play": the first one's mark names the group. "Can't play" takes no "is".
  const names = joinNames(needy.map((m) => m.name))
  const mark = needy.length ? markOf(needy[0]!, room) : undefined
  const who = !mark ? undefined
    : mark === 'cant_play' ? `${names} can't play`
    : `${names} ${needy.length === 1 ? 'is' : 'are'} ${MARK_LABEL[mark].toLowerCase()}`
  const role = me && isHost(room, me) ? 'You are the host' : host ? `${host.name} is the host` : undefined
  return (
    <section className="wp-view wp-launch" aria-label={room.name}>
      <Head title={room.name}>
        <span className="wp-avs wp-launch-avs" role="img" aria-label={`${people.length} in the room`}>
          {people.slice(0, 4).map((m) => <span key={String(m.user_id)} className="wp-av" data-ring={needsAttention(markOf(m, room)) || undefined}><Avatar name={m.name} /></span>)}
          {people.length > 4 && <span className="wp-more">+{people.length - 4}</span>}
        </span>
      </Head>
      {role && <p className="wp-launch-lede">{role}</p>}
      <div className="wp-launch-now" data-material="well" data-empty={empty || undefined}>
        <Still srcs={title.info?.stills} className="wp-launch-still" />
        <div className="wp-launch-cap">
          <span className="wp-launch-what">
            <b>{empty ? 'No Title Yet' : title.parts ? shortTitle(title.parts) : room.name}</b>
            <span>{empty ? noLibrary ?? 'Play any title to watch it in the room.' : `${playing ? 'Playing' : 'Paused'} · ${stamp(at)}${length ? ` / ${stamp(length)}` : ''}`}</span>
          </span>
        </div>
        {!empty && <span className="wp-progress wp-launch-bar" aria-hidden="true"><i style={{ width: `${length ? (at / length) * 100 : 0}%` }} /></span>}
        {/* The poster opens the room's title in the player page; Play shows on hover. Exiting the player returns to the room. */}
        {!empty && (
          <button type="button" className="wp-launch-play" aria-label={`Play ${title.parts ? shortTitle(title.parts) : 'the room\'s title'}`}
            onClick={() => { play({ id: String(room.item_id), title: title.ref?.title ?? '', page: true }); onClose() }}>
            <span aria-hidden="true" data-press-part><PlayIcon /></span>
          </button>
        )}
      </div>
      {who && <p className="wp-launch-warn" data-tone={mark === 'joining' ? undefined : 'warn'}>{who}</p>}
      <OpenPage label="Open Room" onClose={onClose} />
    </section>
  )
}

/** The header menu's content on a wide window. */
export function Launcher({ onClose }: { onClose: () => void }) {
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  if (watchParty?.room) return <InRoom onClose={onClose} />
  if (session.entered) return <Joining />
  return <Away onClose={onClose} />
}
