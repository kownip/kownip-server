// Play in a room. In a room, Play on a title other than the room's own asks what to do with it (play it now, queue it,
// ask the host) instead of opening a personal player. The room's own title, and any title outside a room, play as
// before. Errors that answer a send show as a toast (`SetItemAnswers`, mounted once; it also draws the prompt).
import { useContext, useEffect, useSyncExternalStore } from 'react'
import { ConfirmDialog, useToast } from '@kow/shared'
import { PlayContext, type PlayFn } from '../player/context'
import { addMode, findMe, roomErrorText, sameId } from './roster'
import { useWatchParty } from './useWatchParty'
import type { ClientMsg } from './protocol'

const ASKED_MS = 5000
let askedAt = 0

/** Marks a send to the room whose refusal `SetItemAnswers` should show. */
export function noteAsked() { askedAt = Date.now() }

interface Pending { id: string; title: string; from?: number }
let pending: Pending | null = null
const listeners = new Set<() => void>()
const setPending = (p: Pending | null) => { pending = p; listeners.forEach((l) => l()) }
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
const getPending = () => pending

/** Puts a title in the room, at `from` ms when the person resumes it. */
const setItem = (id: string, from?: number): ClientMsg => ({ t: 'set_item', item_id: id, ...(from ? { position_ms: Math.round(from) } : {}) })

/** The play function of the page. In a room, a title other than the room's opens the prompt (an idle room's host sends
    it straight to the room: there is nothing to replace). On the room's own title, or outside a room, it plays as
    `PlayContext` does. */
export function useRoomPlay(): PlayFn {
  const play = useContext(PlayContext)
  const watchParty = useWatchParty()
  const room = watchParty?.room
  if (!watchParty || !room) return play
  const mode = addMode(room, findMe(watchParty))
  return (item) => {
    if (sameId(room.item_id, item.id)) return play(item)
    if (mode === 'host' && room.item_id === null) {
      askedAt = Date.now()
      watchParty.send(setItem(item.id, item.startMs))
      return
    }
    setPending({ id: item.id, title: item.title, from: item.startMs })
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
  useEffect(() => { if (!inRoom && pending) setPending(null) }, [inRoom])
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
  if (mode === 'host') {
    return (
      <ConfirmDialog
        layer="page" title={picked.title} confirmLabel="Play now" onConfirm={() => send(setItem(id, picked.from))} onCancel={close}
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
