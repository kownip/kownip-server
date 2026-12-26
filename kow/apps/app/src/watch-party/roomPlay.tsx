// Play in a room. In a room, Play on a title other than the room's own asks what to do with it (play it now, queue it,
// ask the host) instead of opening a personal player. The room's own title, and any title outside a room, play as
// before. Errors that answer a send show as a toast (`SetItemAnswers`, mounted once; it also draws the prompt).
import { useContext, useEffect, useSyncExternalStore } from 'react'
import { ConfirmDialog, useToast } from '@kow/shared'
import { useQueryClient, type QueryClient } from '@tanstack/react-query'
import { PlayContext, type PlayFn } from '../player/context'
import { loadProgress } from '../queries/playback'
import { progressKeys } from '../queries/titles'
import { resumeAt } from '../title/playback'
import { stamp } from '../player/time'
import { addMode, findMe, roomErrorText, sameId } from './roster'
import { useWatchParty } from './useWatchParty'
import type { ClientMsg } from './protocol'

const ASKED_MS = 5000
let askedAt = 0

let asks = 0
/** Marks a send to the room whose refusal `SetItemAnswers` should show. A Play that still waits for its place gives way
    to it. */
export function noteAsked() { askedAt = Date.now(); asks++ }

/** `at`: the host plays the title now and is in the middle of it, at this place in ms. The prompt then asks where the room
    starts. */
interface Pending { id: string; title: string; from: Place; at?: number }
let pending: Pending | null = null
const listeners = new Set<() => void>()
const setPending = (p: Pending | null) => { pending = p; listeners.forEach((l) => l()) }
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
const getPending = () => pending

/** Where the room starts a title, in ms, or the read that finds it. Undefined is the beginning. */
type Place = number | undefined | Promise<number | undefined>

/** How long Play waits for the saved place. After that the room starts at the beginning. */
const PLACE_WAIT_MS = 3000

/** Where the host starts a title: `startMs`, else the place that moss has saved for them. The room must be told: it starts a
    title without a place at the beginning. A read that fails gives no place, so Play goes on. */
const placeOf = (client: QueryClient, id: string, startMs: number | undefined): Place => startMs
  ?? client.fetchQuery({ queryKey: progressKeys.item(id), queryFn: () => loadProgress(id, PLACE_WAIT_MS), staleTime: 0, retry: false }).then(resumeAt, () => undefined)

/** Puts a title in the room, at `at` ms or at the beginning. */
function sendItem(send: (msg: ClientMsg) => void, id: string, at?: number) {
  noteAsked()
  send({ t: 'set_item', item_id: id, ...(at ? { position_ms: Math.round(at) } : {}) })
}

/** The host plays a title now. A host who is in the middle of it is asked where the room starts; else it starts at the
    beginning without a question. */
function playNow(send: (msg: ClientMsg) => void, { id, title, from }: Pending) {
  noteAsked()
  const mine = asks
  const go = (at: number | undefined) => {
    if (mine !== asks) return
    if (at) setPending({ id, title, from, at })
    else sendItem(send, id)
  }
  if (from instanceof Promise) void from.then(go)
  else go(from)
}

/** The play function of the page. In a room, a title other than the room's opens the prompt (an idle room's host plays
    it straight away: there is nothing to replace). On the room's own title,
    or outside a room, it plays as `PlayContext` does. */
export function useRoomPlay(): PlayFn {
  const play = useContext(PlayContext)
  const watchParty = useWatchParty()
  const client = useQueryClient()
  const room = watchParty?.room
  if (!watchParty || !room) return play
  const mode = addMode(room, findMe(watchParty))
  return (item) => {
    if (sameId(room.item_id, item.id)) return play(item)
    // Only a host sets the title. The place is read while the prompt shows, so its answer does not wait.
    const from = mode === 'host' ? placeOf(client, item.id, item.startMs) : undefined
    if (mode === 'host' && room.item_id === null) return playNow(watchParty.send, { id: item.id, title: item.title, from })
    setPending({ id: item.id, title: item.title, from })
  }
}

/** The prompt for a title picked in a room, and the room's answer to a recent send that was refused. Mount once per page. */
export function SetItemAnswers() {
  const watchParty = useWatchParty()
  const problem = watchParty?.problem
  const toast = useToast()
  const picked = useSyncExternalStore(subscribe, getPending)
  useEffect(() => {
    if (!problem || Date.now() - askedAt > ASKED_MS) return
    askedAt = 0
    const text = roomErrorText(problem.code)
    if (text) toast(text)
  }, [problem, toast])
  // The room went away under the prompt.
  const inRoom = !!watchParty?.room
  useEffect(() => { if (!inRoom) { asks++; if (pending) setPending(null) } }, [inRoom])
  if (!picked || !watchParty?.room) return null
  const mode = addMode(watchParty.room, findMe(watchParty))
  const send = (msg: ClientMsg, done?: string) => {
    askedAt = Date.now()
    watchParty.send(msg)
    setPending(null)
    if (done) toast(done)
  }
  const close = () => setPending(null)
  const id = picked.id
  const add = (at: 'next' | 'end') => send({ t: 'queue_add', item_id: id, at }, at === 'next' ? 'Playing next' : 'Added to the queue')
  if (mode === 'host' && picked.at) {
    const start = (at?: number) => { sendItem(watchParty.send, id, at); close() }
    return (
      <ConfirmDialog
        layer="page" title={picked.title} confirmLabel={`From ${stamp(Math.floor(picked.at / 1000))}`} onConfirm={() => start(picked.at)} onCancel={close}
        actions={<button type="button" className="btn" onClick={() => start()}>From the beginning</button>}
      >
        Where does the room start?
      </ConfirmDialog>
    )
  }
  if (mode === 'host') {
    return (
      <ConfirmDialog
        layer="page" title={picked.title} confirmLabel="Play now" onConfirm={() => { close(); playNow(watchParty.send, picked) }} onCancel={close}
        actions={<>
          <button type="button" className="btn" onClick={() => add('next')}>Play next</button>
          <button type="button" className="btn" onClick={() => add('end')}>Add to queue</button>
        </>}
      >
        The room is watching something else.
      </ConfirmDialog>
    )
  }
  if (mode === 'add') {
    return <ConfirmDialog layer="page" title={picked.title} confirmLabel="Add to queue" onConfirm={() => add('end')} onCancel={close}>Add it to the room's queue.</ConfirmDialog>
  }
  if (mode === 'ask') {
    return (
      <ConfirmDialog layer="page" title={picked.title} confirmLabel="Ask the host" onConfirm={() => send({ t: 'queue_request', item_id: id }, 'Sent to the host')} onCancel={close}>
        The host decides whether it joins the queue.
      </ConfirmDialog>
    )
  }
  return <ConfirmDialog layer="page" title={picked.title} confirmLabel="" hideConfirm onConfirm={close} onCancel={close}>Only the host can add titles.</ConfirmDialog>
}
