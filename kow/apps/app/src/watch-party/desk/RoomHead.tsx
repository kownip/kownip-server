// The room's name and its two pills: what it does now, and who may come in.
import type { ReactNode } from 'react'
import { Pill } from '@kow/shared'
import { noTitle } from '../roster'
import { useWatchParty } from '../useWatchParty'
import { accessLabel } from '../views/RoomSettings'

const PHASE = { playing: 'Playing', paused: 'Paused', waiting: 'Waiting', ended: 'Ended', idle: 'Picking a title' } as const

/** `lead` goes before the name (the page's Back), `children` after the pills. */
export function RoomHead({ lead, children }: { lead?: ReactNode; children?: ReactNode }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const members = watchParty.members
  const count = new Set(members.map((m) => String(m.user_id))).size
  const word = !watchParty.connected ? 'Reconnecting…' : noTitle(room) ? PHASE.idle : PHASE[room.phase]
  return (
    <div className="dk-head-row">
      {lead}
      <h1 className="dk-room-name">{room.name}</h1>
      <Pill tone={word === 'Playing' ? 'positive' : 'neutral'}>{word}</Pill>
      <span className="kow-pill">{accessLabel(room.settings.access)} · {count} of {room.settings.max_members}</span>
      {children}
    </div>
  )
}
