// The room's queue: one row of cards that scrolls sideways. The title that plays now first (where no Now Playing card shows it), then the queued titles (the first is
// marked Next), then, dimmer, what plays when the queue is empty. The host moves, removes and starts titles, and answers requests; a member removes only
// their own and adds or asks as the room's rule allows.
import { useEffect, useRef } from 'react'
import { BackIcon, Menu, scrollBehavior, useScrollMark, useToast } from '@kow/shared'
import { useQueueCard, useQueueCards } from '../../queries/watchParty'
import type { QueueEntry, SuggestReason, Suggested } from '../protocol'
import { addMode, findMe, noTitle, sameId } from '../roster'
import { noteAsked } from '../roomPlay'
import { Still } from '../roomTitle'
import { useWatchParty } from '../useWatchParty'
import { Progress, useNowState } from '../views/NowPlaying'
import './QueueBar.css'

export const REASON_LABEL: Record<SuggestReason, string> = {
  next_episode: 'Next episode',
  next_in_collection: 'Next in collection',
  continue_watching: 'Continue watching',
  room_history: 'Watched here before',
  latest_added: 'Recently added',
  same_genre: 'Same genre',
  latest_added_any: 'Recently added',
  pick: 'Pick for you',
}

function CardFace({ id, mark, dim }: { id: string | number; mark?: string; dim?: boolean }) {
  const card = useQueueCard(id).data
  return (
    <>
      <Still srcs={card?.srcs} className="qb-thumb" />
      <span className="qb-text">
        <span className="qb-mark" data-dim={dim || undefined} data-none={!mark || undefined}>{mark ?? ' '}</span>
        <span className="qb-title">{card?.title ?? '…'}</span>
        {card?.sub && <span className="qb-sub">{card.sub}</span>}
      </span>
    </>
  )
}

/** The title that plays, on a phone: its state, a line for how much has played, and a tap that opens the player. While the
    host waits for this person the card is wider and holds Join, and a tap anywhere on it joins (the button covers the card). */
function NowCard({ onOpen, onJoin }: { onOpen?: () => void; onJoin?: () => void }) {
  const room = useWatchParty()!.room!
  const title = useQueueCard(room.item_id!).data?.title ?? 'title'
  const { word, shown, length } = useNowState()
  const face = <><CardFace id={room.item_id!} mark={word} /><Progress shown={shown} length={length} /></>
  if (onJoin) return <li className="qb-card" data-now data-join>{face}<button type="button" className="btn primary qb-join" aria-label={`Join ${title}`} onClick={onJoin}>Join</button></li>
  if (!onOpen) return <li className="qb-card" data-now>{face}</li>
  return <li className="qb-item" data-now><button type="button" className="qb-card" aria-label={`Open player: ${title}, ${word}`} onClick={onOpen}>{face}</button></li>
}

function EntryCard({ entry, index, last }: { entry: QueueEntry; index: number; last: boolean }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const me = findMe(watchParty.members, watchParty.memberId)
  const host = addMode(room, me) === 'host'
  const mine = !!me && sameId(entry.added_by, me.user_id)
  const title = useQueueCard(entry.item_id).data?.title ?? 'title'
  const send: typeof watchParty.send = (msg) => { noteAsked(); watchParty.send(msg) }
  const face = <CardFace id={entry.item_id} mark={index === 0 ? 'Next' : undefined} />
  if (!host && !mine) return <li className="qb-card" data-queued>{face}</li>
  const items = host
    ? [
        { label: 'Play now', onSelect: () => send({ t: 'set_item', item_id: entry.item_id }) },
        { label: 'Move earlier', onSelect: () => send({ t: 'queue_move', id: entry.id, to: index - 1 }), disabled: index === 0 },
        { label: 'Move later', onSelect: () => send({ t: 'queue_move', id: entry.id, to: index + 1 }), disabled: last },
        { label: 'Remove', tone: 'danger' as const, onSelect: () => send({ t: 'queue_remove', id: entry.id }) },
      ]
    : [{ label: 'Remove', tone: 'danger' as const, onSelect: () => send({ t: 'queue_remove', id: entry.id }) }]
  return (
    <li className="qb-item" data-queued>
      <Menu label={`${title}, in the queue`} triggerLabel={`${title}, queue options`} triggerClassName="qb-card" items={items}>{face}</Menu>
    </li>
  )
}

function SuggestedCard({ s }: { s: Suggested }) {
  const watchParty = useWatchParty()!
  const toast = useToast()
  const room = watchParty.room!
  const mode = addMode(room, findMe(watchParty.members, watchParty.memberId))
  const title = useQueueCard(s.item_id).data?.title ?? 'title'
  const face = <CardFace id={s.item_id} mark={REASON_LABEL[s.reason]} dim />
  if (mode === 'none') return <li className="qb-card" data-suggested>{face}</li>
  const ask = mode === 'ask'
  const click = () => {
    noteAsked()
    watchParty.send(ask ? { t: 'queue_request', item_id: s.item_id } : { t: 'queue_add', item_id: s.item_id, at: 'end' })
    toast(ask ? 'Sent to the host' : 'Added to the queue')
  }
  return (
    <li className="qb-item" data-suggested>
      <button type="button" className="qb-card" aria-label={ask ? `Ask the host to add ${title}` : `Add ${title} to the queue`} onClick={click}>{face}</button>
    </li>
  )
}

function Requests() {
  const watchParty = useWatchParty()!
  const requests = watchParty.room!.requests
  const cards = useQueueCards(requests.map((r) => r.item_id))
  if (requests.length === 0) return null
  const items = requests.flatMap((r, i) => {
    const who = watchParty.members.find((m) => sameId(m.user_id, r.by))?.name ?? 'Someone'
    const title = cards[i]?.title ?? 'a title'
    return [
      { group: `${who} asks for ${title}` },
      { label: 'Accept', key: `a${r.id}`, onSelect: () => { noteAsked(); watchParty.send({ t: 'request_answer', id: r.id, accept: true }) } },
      { label: 'Decline', key: `d${r.id}`, onSelect: () => { noteAsked(); watchParty.send({ t: 'request_answer', id: r.id, accept: false }) } },
    ]
  })
  return <Menu label="Requests" triggerClassName="btn qb-requests" items={items}>Requests · {requests.length}</Menu>
}

function MyRequests() {
  const watchParty = useWatchParty()!
  const me = findMe(watchParty.members, watchParty.memberId)
  const mine = watchParty.room!.requests.filter((r) => me && sameId(r.by, me.user_id))
  if (mine.length === 0) return null
  return <p className="qb-wait">Waiting for the host · {mine.length}</p>
}

/** The queue bar. Mount it in a room. `now`: the title that plays comes first, where nothing else shows it (over the player
    and on the wide Watch Party page). `compact`: the phone's row, with small cards; `onOpen` opens the player from the title
    that plays, and `onJoin` (the host started it and this person is not there yet) puts Join in that card. In the room's own view (`.wp-home`), with a mouse,
    two arrows in the head move the row when it holds more than fits. */
export function QueueBar({ now = false, compact = false, onOpen, onJoin }: { now?: boolean; compact?: boolean; onOpen?: () => void; onJoin?: () => void }) {
  const watchParty = useWatchParty()
  const room = watchParty?.room
  const bar = useRef<HTMLElement>(null)
  const row = useRef<HTMLUListElement>(null)
  const scrolled = useScrollMark()
  const count = room ? room.queue.length + room.suggested.length : 0
  // Whether the row has more on each side, for the arrows. Written to the DOM: a scroll draws nothing again.
  const ends = () => {
    const el = row.current
    if (!el) return
    bar.current?.toggleAttribute('data-before', el.scrollLeft > 1)
    bar.current?.toggleAttribute('data-after', el.scrollLeft + el.clientWidth < el.scrollWidth - 1)
  }
  useEffect(() => {
    ends()
    if (!row.current || typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(ends)
    ro.observe(row.current)
    return () => ro.disconnect()
  }, [count, now])
  if (!watchParty || !room) return null
  const step = (way: 1 | -1) => row.current?.scrollBy({ left: way * row.current.clientWidth, behavior: scrollBehavior() })
  const playing = now && !noTitle(room)
  const host = addMode(room, findMe(watchParty.members, watchParty.memberId)) === 'host'
  return (
    <section ref={bar} className="qb" data-compact={compact || undefined} aria-label="Queue">
      <div className="qb-head">
        <h2 className="qb-h">Queue</h2>
        {host ? <Requests /> : <MyRequests />}
        {/* A shortcut for the mouse: touch and trackpads scroll the row, and Tab moves through its cards. */}
        <span className="qb-steps" aria-hidden="true">
          <button type="button" className="icon-btn" tabIndex={-1} title="Earlier" onClick={() => step(-1)}><BackIcon /></button>
          <button type="button" className="icon-btn" tabIndex={-1} title="More" onClick={() => step(1)}><BackIcon /></button>
        </span>
      </div>
      <ul ref={row} className="qb-row" onScroll={(e) => { scrolled(e); ends() }}>
        {playing && (compact ? <NowCard onOpen={onOpen} onJoin={onJoin} />
          : <li className="qb-card" data-now><CardFace id={room.item_id!} mark="Now playing" /></li>)}
        {room.queue.map((e, i) => <EntryCard key={e.id} entry={e} index={i} last={i === room.queue.length - 1} />)}
        {!playing && count === 0 && <li className="qb-empty">Nothing queued.</li>}
        {room.suggested.length > 0 && <li className="qb-divider" role="separator" aria-hidden="true" />}
        {room.suggested.map((s) => <SuggestedCard key={s.item_id} s={s} />)}
      </ul>
    </section>
  )
}
