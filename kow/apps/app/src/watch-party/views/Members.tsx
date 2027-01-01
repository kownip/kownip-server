import type { ReactNode } from 'react'
import { AddIcon, Avatar, ConfirmDialog, CrownIcon, Menu } from '@kow/shared'
import { isActing, isHost, isHostLike, findMe, MARK_LABEL, sameId, shownMark, type MarkKind } from '../roster'
import type { Member } from '../protocol'
import { useDraft } from '../draft'
import { useWatchParty } from '../useWatchParty'

/* ---- in a room ---- */

function MarkText({ kind }: { kind: MarkKind }) {
  return <span className="wp-mark" data-mark={kind}>{MARK_LABEL[kind]}</span>
}

/** The colour of a member's status dot: in sync or ready, quiet (idle or offline), or asking for attention. */
export const dotOf = (kind: MarkKind): 'sync' | 'quiet' | 'warn' => (kind === 'sync' || kind === 'ready' ? 'sync' : kind === 'idle' || kind === 'offline' ? 'quiet' : 'warn')

/** One member: avatar with the status dot, name, crown or Acting host, and the mark. With `actions` (the host or acting
    host looking at someone they may act on) the whole row is a button that opens a menu of them. */
export function MemberRow({ m, children, plain, actions }: { m: Member; children?: ReactNode; plain?: boolean; actions?: MemberAction[] }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const host = isHost(room, m)
  const acting = isActing(room, m)
  const kind = shownMark(m, watchParty)
  const body = (
    <>
      <span className="wp-avatar"><Avatar name={m.name} />{!plain && <i className="wp-dot" data-dot={dotOf(kind)} aria-hidden="true" />}</span>
      <span className="wp-name-wrap">
        <span className="wp-name">{m.name}</span>
        {host && <span className="wp-crown" role="img" aria-label="Host"><CrownIcon /></span>}
      </span>
      {acting && <span className="wp-mark">Acting Host</span>}
      {plain ? kind !== 'sync' && <MarkText kind={kind} /> : <span className="wp-state-text" data-mark={kind}>{MARK_LABEL[kind]}</span>}
    </>
  )
  return (
    <li className="wp-member" data-offline={!m.connected || undefined} data-acts={actions?.length ? '' : undefined}>
      {actions?.length
        ? <Menu label={`Actions for ${m.name}`} triggerLabel={`${m.name}, ${MARK_LABEL[kind]}. Actions`} triggerTitle={m.name} triggerClassName="wp-member-btn" phoneAlign="end"
            items={actions.map((x) => ({ label: x.label, tone: x.tone, onSelect: x.onSelect }))}>{body}</Menu>
        : body}
      {children}
    </li>
  )
}

/** What the host or acting host may do to each member, with Remove from room asking first. `confirm` is the dialog to render. */
export function useMemberMenu(): { actionsFor: (m: Member) => MemberAction[]; confirm: ReactNode } {
  const watchParty = useWatchParty()!
  const actionsFor = useMemberActions()
  const [removing, setRemoving] = useDraft<Member | null>('people/removing', null)
  const confirm = removing && (
    <ConfirmDialog layer="page" title={`Remove ${removing.name}?`} confirmLabel="Remove From Room" tone="danger"
      onCancel={() => setRemoving(null)} onConfirm={() => { watchParty.send({ t: 'kick', user_id: removing.user_id }); setRemoving(null) }}>
      {removing.name} leaves the room now and can join again only when you invite them.
    </ConfirmDialog>
  )
  return { actionsFor: (m) => actionsFor(m).map((x) => (x.id === 'kick' ? { ...x, onSelect: () => setRemoving(m) } : x)), confirm }
}

/** The members, each row with its menu for the host or acting host. Remove from room asks first. */
export function MemberList() {
  const watchParty = useWatchParty()!
  const { actionsFor, confirm } = useMemberMenu()
  return (
    <>
      <ul className="wp-members" aria-label="Members">
        {watchParty.members.map((m) => <MemberRow key={String(m.user_id)} m={m} actions={actionsFor(m)} />)}
      </ul>
      {confirm}
    </>
  )
}

/** The people in the room: the members on one panel, with the Invite chip centred under it. */
export function RoomPeople({ onInvite }: { onInvite: () => void }) {
  return (
    <div className="wp-folk">
      <div className="wp-folk-list" data-material="panel"><MemberList /></div>
      <button type="button" className="btn wp-invite" data-material="control" data-key="invite" onClick={onInvite}><AddIcon />Invite</button>
    </div>
  )
}

export interface MemberAction { id: 'transfer' | 'acting' | 'kick'; label: string; tone?: 'danger'; onSelect: () => void }

/** What the person may do to another member. Empty for themselves and for someone who is not the host or acting host.
    - Make host: the host, for a connected member.
    - Make acting host: the acting host, for a connected member with their own access who is not the host.
    - Remove from room: the host for anyone, the acting host for anyone but the host. */
export function useMemberActions(): (m: Member) => MemberAction[] {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const me = findMe(watchParty)
  const like = isHostLike(room, me)
  const imHost = !!me && isHost(room, me)
  return (m) => {
    if (!like || (me && sameId(m.user_id, me.user_id))) return []
    const targetHost = isHost(room, m)
    return [
      ...(imHost && m.connected ? [{ id: 'transfer' as const, label: 'Make Host', onSelect: () => watchParty.send({ t: 'transfer', user_id: m.user_id }) }] : []),
      ...(!imHost && !targetHost && m.connected && m.own_access ? [{ id: 'acting' as const, label: 'Make Acting Host', onSelect: () => watchParty.send({ t: 'transfer_acting', user_id: m.user_id }) }] : []),
      ...(imHost || !targetHost ? [{ id: 'kick' as const, label: 'Remove From Room', tone: 'danger' as const, onSelect: () => watchParty.send({ t: 'kick', user_id: m.user_id }) }] : []),
    ]
  }
}
