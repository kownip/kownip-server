// The rooms that the person left. Leaving is only a message on the line to the room, and a line that is gone, or dead,
// loses it. So the browser remembers the room, for each user, until moss does not count the person there any more: no
// page enters it by itself, and moss hears the leave as soon as it answers again.
import { useQuery } from '@tanstack/react-query'
import { afterSilence, defineKey, defineKeys, readStored, useStored, writeStored } from '@kow/shared'
import { currentWatchPartyRoom, useRefreshWatchPartyRooms, WATCH_PARTY_KEYS, watchPartySocketUrl } from '../queries/watchParty'
import { playbackEngine } from '../player/engine'
import { randomId } from '../randomId'
import { APP_KEYS } from '../storageKeys'
import { helloFrame, parseServer, type ClientMsg } from './protocol'

/** When each room was left (Date.now()), by the room's id. */
type Leaves = Readonly<Record<string, number>>

const NONE: Leaves = {}
const leavesKey = defineKeys<Leaves>((user) => defineKey<Leaves>(`${APP_KEYS.watchPartyLeavesPrefix}${user}`, NONE, (raw) =>
  typeof raw === 'object' && raw !== null && !Array.isArray(raw) && Object.values(raw).every((at) => typeof at === 'number') ? raw as Leaves : undefined))

/** Moss is asked this often while a leave is open. */
const ASK_MS = 5000
/** The leave on the room's own line gets this long before another line repeats it. */
const FIRST_MS = 3000
/** A line that has not taken the leave after this long is given up; the next question opens another one. */
const SAY_MS = 5000

export function rememberLeave(user: string, room: string): void {
  writeStored(leavesKey(user), { ...readStored(leavesKey(user)), [room]: Date.now() })
}

export function forgetLeave(user: string, room: string): void {
  const { [room]: was, ...rest } = readStored(leavesKey(user))
  if (was !== undefined) writeStored(leavesKey(user), rest)
}

/** Connects once to say `leave`. Moss closes the line when it has it. */
function sayLeave(room: string): Promise<void> {
  return new Promise((resolve) => {
    const ws = new WebSocket(watchPartySocketUrl(room))
    const say = (msg: ClientMsg) => ws.send(JSON.stringify(msg))
    const end = () => { stop(); ws.close(); resolve() }
    const stop = afterSilence(SAY_MS, end)
    ws.onopen = () => say(helloFrame(randomId(), playbackEngine()))
    ws.onmessage = (ev) => {
      const msg = typeof ev.data === 'string' ? parseServer(ev.data) : null
      if (msg?.t === 'welcome') say({ t: 'leave' })
      else if (msg?.t === 'error' || msg?.t === 'removed' || msg?.t === 'ended') end()
    }
    ws.onclose = end
  })
}

/** Forgets the rooms that moss does not count the person in any more, and repeats the leave of one that it does. */
async function tellLeaves(user: string): Promise<null> {
  const current = await currentWatchPartyRoom()
  for (const [room, at] of Object.entries(readStored(leavesKey(user)))) {
    if (String(current?.id) !== room) forgetLeave(user, room)
    else if (Date.now() - at >= FIRST_MS) await sayLeave(room)
  }
  return null
}

/** The rooms that `user` left and that moss may still count them in. While there is one, moss is asked and told. */
export function useLeaves(user: string | null, on: boolean): Leaves {
  const [leaves] = useStored(leavesKey(user ?? ''))
  const refresh = useRefreshWatchPartyRooms()
  const open = on && user !== null && Object.keys(leaves).length > 0
  useQuery({
    queryKey: [...WATCH_PARTY_KEYS.leaves, user],
    queryFn: async () => { const done = await tellLeaves(user!); void refresh(); return done },
    enabled: open, refetchInterval: ASK_MS, refetchIntervalInBackground: true, retry: false, staleTime: 0, gcTime: 0,
  })
  return leaves
}
