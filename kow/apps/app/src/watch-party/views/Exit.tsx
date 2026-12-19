import { useState } from 'react'
import { ConfirmDialog, MoreGroup, SignOutIcon } from '@kow/shared'
import { leaveHandover } from '../roster'
import { useWatchPartySession } from '../session'
import { useWatchParty } from '../useWatchParty'

const LEAVE = 'Leave Room'

/** The one way out of a room. `form` is the danger row that ends Room Settings (as Sign out on More), or the
    wide page's button. Each opens the same dialog. `done` runs after the person leaves or ends the
    room (the panel closes). */
export function LeaveRoom({ form, done }: { form: 'row' | 'button'; done: () => void }) {
  const [asking, setAsking] = useState(false)
  const ask = () => setAsking(true)
  return (
    <>
      {form === 'row' ? <MoreGroup group={{ label: 'Leave', hideLabel: true, items: [{ key: 'leave', label: LEAVE, icon: <SignOutIcon />, tone: 'danger', onSelect: ask }] }} />
        : <button type="button" className="btn wp-leave-btn" data-material="control" onClick={ask}><SignOutIcon />{LEAVE}</button>}
      {asking && <LeaveDialog onCancel={() => setAsking(false)} done={done} />}
    </>
  )
}

/** Asks before leaving. The host chooses: leave (the next host is named), or end the room for everyone. Moss lets only the host
    end it, so everyone else, the acting host too, gets Leave and Cancel. Enter means Leave, never End room. */
function LeaveDialog({ onCancel, done }: { onCancel: () => void; done: () => void }) {
  const watchParty = useWatchParty()!
  const session = useWatchPartySession()
  const { imHost, heir } = leaveHandover(watchParty.room!, watchParty.members, watchParty.memberId)
  const leave = () => { onCancel(); watchParty.send({ t: 'leave' }); session.exit(); done() }
  const end = () => { onCancel(); watchParty.send({ t: 'end' }); done() }
  return (
    <ConfirmDialog layer="page" title={imHost ? 'Leave or end the room?' : 'Leave the room?'} confirmLabel="Leave" onCancel={onCancel} onConfirm={leave}
      actions={imHost && <button type="button" className="btn danger" onClick={end}>End room</button>}>
      {imHost ? (
        <div className="wp-leave-how">
          <p><b>Leave:</b> {heir ? `${heir.name} becomes the host.` : 'nobody else here can be the host, so the room closes.'}</p>
          <p><b>End room:</b> the room closes for everyone.</p>
        </div>
      ) : 'The room goes on without you.'}
    </ConfirmDialog>
  )
}
