// The Watch Party switch and the placement choice in Preferences. Turning it off in a room asks first, then leaves the room.
import { useState } from 'react'
import { ConfirmDialog, Segmented, Switch } from '@kow/shared'
import { setWatchPartyEnabled, setWatchPartyPlace, useWatchPartyEnabled, useWatchPartyPlace, useUserKey } from '../watch-party/enabled'
import { leaveHandover } from '../watch-party/roster'
import { useWatchPartySession } from '../watch-party/session'
import { useWatchParty } from '../watch-party/useWatchParty'

export function WatchPartySwitch() {
  const user = useUserKey()
  const on = useWatchPartyEnabled()
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  const [asking, setAsking] = useState(false)
  const room = watchParty?.room ?? null
  const heir = room ? leaveHandover(room, watchParty!).heir : undefined

  const turnOff = (who: string) => {
    // Give up the membership first (a host hands the room to the heir), then close the socket.
    if (watchParty?.room) watchParty.send({ t: 'leave' })
    if (session.entered) session.exit()
    setWatchPartyEnabled(who, false)
  }
  const change = (next: boolean) => {
    if (!user) return
    if (next) setWatchPartyEnabled(user, true)
    else if (room) setAsking(true)
    else turnOff(user)
  }

  return (
    <>
      <Switch label="Watch Party" checked={on} disabled={!user} onChange={change} />
      {asking && room && (
        <ConfirmDialog layer="page" title="Turn off Watch Party?" confirmLabel="Leave and turn off" tone="danger"
          onCancel={() => setAsking(false)} onConfirm={() => { setAsking(false); if (user) turnOff(user) }}>
          You leave the room {room.name}.{heir && <> You are the host. {heir.name} becomes the host when you leave.</>}
        </ConfirmDialog>
      )}
    </>
  )
}

const OPTIONS = ['Bottom bar', 'Top bar']

/** Where Watch Party sits on a phone: a tab in the bottom bar, or a button in the top bar. */
export function WatchPartyPlaceSetting() {
  const user = useUserKey()
  const place = useWatchPartyPlace()
  return (
    <Segmented label="Watch Party placement" options={OPTIONS} value={place === 'top' ? 'Top bar' : 'Bottom bar'} disabled={!user}
      onChange={(label) => { if (user) setWatchPartyPlace(user, label === 'Top bar' ? 'top' : 'bottom') }} />
  )
}

