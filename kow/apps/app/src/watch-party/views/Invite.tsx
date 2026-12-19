import { useState } from 'react'
import { AddIcon, Avatar, CheckIcon, CloneIcon, ConfirmDialog, LinkIcon, SearchIcon, TextInput, copyText } from '@kow/shared'
import { useCurrentWatchPartyRoom, useInvitable, type WatchPartyInvitable } from '../../queries/watchParty'
import { isHostLike, findMe } from '../roster'
import { useWatchPartySession } from '../session'
import { useWatchParty } from '../useWatchParty'
import { IconAct } from './NowPlaying'

/* ---- invite ---- */

/** Find people to invite (the host or acting host; moss refuses anyone else), then the code with Copy invite link and
    Copy code. A guest sees the field turned off, and shares the link or the code. */
export function InviteBody() {
  const watchParty = useWatchParty()!
  const session = useWatchPartySession()
  const id = session.entered?.id
  const room = watchParty.room!
  const like = isHostLike(room, findMe(watchParty.members, watchParty.memberId))
  const [find, setFind] = useState('')
  const [sent, setSent] = useState<string[]>([])
  const [ask, setAsk] = useState<WatchPartyInvitable | null>(null)
  // Only the host or acting host gets the people to invite.
  const people = useInvitable(like ? id : undefined)
  const shown = (people.data ?? []).filter((u) => u.name.toLowerCase().includes(find.trim().toLowerCase()))
  const uninvite = (u: WatchPartyInvitable) => {
    watchParty.send({ t: 'uninvite', user_id: u.id })
    setSent((list) => list.filter((id) => id !== u.id))
  }
  const invite = (u: WatchPartyInvitable, share: boolean) => {
    watchParty.send({ t: 'invite', user_ids: [u.id] })
    if (share) watchParty.send({ t: 'share', user_ids: [u.id] })
    setSent((list) => [...list, u.id])
    setAsk(null)
  }
  return (
    <>
      <div className="wp-find">
        <SearchIcon />
        <TextInput aria-label="Find people to invite" placeholder={like ? 'Find people to invite' : 'Only the host can invite people'} disabled={!like}
          value={find} autoComplete="off" onChange={(e) => setFind(e.target.value)} />
      </div>
      {like && (
        <>
          <ul className="wp-people" aria-label="People">
            {shown.map((u) => {
              const on = sent.includes(u.id)
              return (
                <li key={u.id} className="wp-person" data-sent={on || undefined}>
                  <span className="wp-avatar"><Avatar name={u.name} /></span>
                  <span className="wp-main">
                    <b>{u.name}</b>
                    {on ? <span>Invited</span> : !u.own_access && <span className="wp-person-warn">Can't open this title</span>}
                  </span>
                  <button type="button" className="icon-btn wp-join" data-material="control" data-on={on || undefined}
                    aria-label={on ? `Uninvite ${u.name}` : `Invite ${u.name}`} title={on ? 'Uninvite' : 'Invite'}
                    onClick={() => (on ? uninvite(u) : u.own_access ? invite(u, false) : setAsk(u))}>{on ? <CheckIcon /> : <AddIcon />}</button>
                </li>
              )
            })}
          </ul>
          {people.isSuccess && shown.length === 0 && <p className="wp-note">No one to invite.</p>}
          {people.isError && <p className="wp-note" role="alert">Could not load the people.</p>}
        </>
      )}
      <h3 className="wp-sub">Share</h3>
      <CodeCard />
      {ask && (
        <ConfirmDialog layer="page" title="Share this title?" confirmLabel="Share" onCancel={() => setAsk(null)} onConfirm={() => invite(ask, true)}>
          {ask.name} can't access this title. Share it for this room?
        </ConfirmDialog>
      )}
    </>
  )
}

/** The room code with Copy invite link and Copy code. */
export function CodeCard() {
  const code = useCurrentWatchPartyRoom().data?.code
  const [copied, setCopied] = useState<'link' | 'code' | null>(null)
  const link = code ? inviteLink(code) : ''
  const copy = (what: 'link' | 'code') => {
    const text = what === 'link' ? link : code
    if (!text) return
    void copyText(text).then((ok) => {
      if (!ok) return
      setCopied(what)
      window.setTimeout(() => setCopied(null), 2000)
    })
  }
  return (
    <div className="wp-code" data-material="well">
      <span className="wp-code-text"><span>Room code</span><b>{code ?? '…'}</b></span>
      <IconAct label={copied === 'link' ? 'Copied' : 'Copy invite link'} disabled={!code} onClick={() => copy('link')}>{copied === 'link' ? <CheckIcon /> : <LinkIcon />}</IconAct>
      <IconAct label={copied === 'code' ? 'Copied' : 'Copy code'} disabled={!code} onClick={() => copy('code')}>{copied === 'code' ? <CheckIcon /> : <CloneIcon />}</IconAct>
    </div>
  )
}

/** The absolute address of the join page for a code: this app's address with `#/watch-party/<code>`. */
export function inviteLink(code: string, page: Pick<Location, 'origin' | 'pathname' | 'search'> = location): string {
  return `${page.origin}${page.pathname}${page.search}#/watch-party/${encodeURIComponent(code)}`
}
