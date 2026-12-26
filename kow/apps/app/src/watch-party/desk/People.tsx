// The people in the room, in the rail beside the screen: one row each (name and status), then Invite. The host or acting host
// opens a member's actions from the row.
import { Avatar, CrownIcon, Drawer, InviteIcon, Menu } from '@kow/shared'
import { isHost, MARK_LABEL, sameId, shownMark, type MarkKind } from '../roster'
import type { Member, Room } from '../protocol'
import { useClearDraft, useDraft } from '../draft'
import { useWatchParty } from '../useWatchParty'
import { InviteBody } from '../views/Invite'
import { dotOf, useMemberMenu } from '../views/Members'

/** The host's row says Host in place of a mark, except while the first title waits to see who is ready. */
const saysHost = (room: Room, m: Member, kind: MarkKind) => isHost(room, m) && kind !== 'reconnecting' && !room.starting

function Status({ m }: { m: Member }) {
  const watchParty = useWatchParty()!
  const kind = shownMark(m, watchParty)
  if (saysHost(watchParty.room!, m, kind)) return <span className="dk-status"><CrownIcon />Host</span>
  return <span className="dk-status" data-dot={dotOf(kind)}><i className="dk-dot" aria-hidden="true" />{MARK_LABEL[kind]}</span>
}

export function People() {
  const watchParty = useWatchParty()!
  const { actionsFor, confirm } = useMemberMenu()
  const [inviting, setInviting] = useDraft('invite/open', false)
  const clear = useClearDraft()
  const room = watchParty.room!
  const people = watchParty.members
  return (
    <section className="dk-people" aria-label="Members">
      <h2 className="dk-rail-h">People · {people.length}</h2>
      <ul className="dk-plist">
        {people.map((m) => {
          const mine = sameId(m.user_id, watchParty.userId)
          const actions = actionsFor(m)
          const kind = shownMark(m, watchParty)
          const body = (
            <>
              <span className="dk-face" data-me={mine || undefined}><Avatar name={m.name} /></span>
              <span className="dk-person-text">
                <span className="dk-person-name">{m.name}{mine && ' (you)'}</span>
                <Status m={m} />
              </span>
            </>
          )
          return (
            <li key={String(m.user_id)} className="dk-person" data-offline={!m.connected || undefined}>
              {actions.length
                ? <Menu label={`Actions for ${m.name}`} triggerLabel={`${m.name}, ${saysHost(room, m, kind) ? 'Host' : MARK_LABEL[kind]}. Actions`} triggerTitle={m.name}
                    triggerClassName="dk-person-in" phoneAlign="end" items={actions.map((x) => ({ label: x.label, tone: x.tone, onSelect: x.onSelect }))}>{body}</Menu>
                : <div className="dk-person-in">{body}</div>}
            </li>
          )
        })}
      </ul>
      <button type="button" className="btn dk-invite-btn" data-material="control" onClick={() => setInviting(true)}><InviteIcon />Invite</button>
      {confirm}
      {inviting && <Drawer title="Invite" onClose={() => clear('invite')}><div className="dk-invite"><InviteBody /></div></Drawer>}
    </section>
  )
}
