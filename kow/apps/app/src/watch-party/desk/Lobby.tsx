// The Watch Party page outside a room: what a room is, Create room and Join with a code, and the rooms to join as tiles.
import { useEffect, useEffectEvent, useRef } from 'react'
import { useSearchParams } from 'react-router'
import { AddIcon, Avatar, CrownIcon, JoinIcon, LockIcon, TextInput } from '@kow/shared'
import { useRoomItem, type WatchPartyListEntry } from '../../queries/watchParty'
import { Still } from '../roomTitle'
import { shortTitle, sameId, titleParts } from '../roster'
import { useClearDraft, useDraft } from '../draft'
import { CreateRoomField } from '../StartWatchParty'
import { Farewell, access, useJoinByCode, useRoomJoin } from '../views/Browse'
import { useWatchPartySession } from '../session'

function Faces({ e }: { e: WatchPartyListEntry }) {
  const others = e.members.filter((m) => !sameId(m.id, e.host.id)).slice(0, 3)
  return (
    <span className="dk-faces" aria-hidden="true">
      <span className="dk-face-host"><CrownIcon /><Avatar name={e.host.name} /></span>
      {others.map((m) => <Avatar key={m.id} name={m.name} />)}
    </span>
  )
}

function Tile({ e, asking, code, setCode, onJoin, onSubmit }: {
  e: WatchPartyListEntry; asking: boolean; code: string; setCode: (v: string) => void; onJoin: () => void; onSubmit: () => void
}) {
  const art = useRoomItem(e.item?.id ?? null, e.item?.kind, null).data
  const title = e.item ? shortTitle(titleParts(e.item.title)) : undefined
  const how = access(e)
  return (
    <li className="dk-tile" data-material="tile">
      <div className="dk-art">
        <Still srcs={art?.stills} className="dk-art-still" />
        {how && <span className="kow-pill dk-art-tag">{how.lock && <LockIcon />}{how.text}</span>}
      </div>
      <div className="dk-tile-body">
        <b>{e.name}</b>
        <span className="dk-tile-title" data-none={title ? undefined : ''}>{title ?? 'No title yet'}</span>
        <div className="dk-tile-foot">
          <Faces e={e} />
          <span className="dk-tile-who">{e.member_count} {e.member_count === 1 ? 'member' : 'members'}</span>
          <button type="button" className="btn" data-material="control" disabled={e.full} onClick={onJoin}
            aria-label={`Join ${e.name}${how ? ` (${how.text})` : ''}`} aria-expanded={e.join === 'locked' ? asking : undefined}><JoinIcon />Join</button>
        </div>
        {asking && (
          <form className="dk-inline" onSubmit={(ev) => { ev.preventDefault(); onSubmit() }}>
            <TextInput aria-label={`Code for ${e.name}`} placeholder="Room code" value={code} autoComplete="off" data-autofocus onChange={(ev) => setCode(ev.target.value)} />
            <button type="submit" className="btn primary" disabled={!code.trim()}>Join</button>
          </form>
        )}
      </div>
    </li>
  )
}

function Rooms() {
  const { list, rooms, ownListed, asking, code, setCode, join, submitCode } = useRoomJoin()
  return (
    <section className="dk-rooms" aria-label="Rooms You Can Join">
      <div className="dk-head"><h2>Rooms You Can Join</h2></div>
      {!!rooms?.length && (
        <ul className="dk-grid" aria-label="Rooms">
          {rooms.map((e) => (
            <Tile key={e.id} e={e} asking={asking === e.id} code={code} setCode={setCode} onJoin={() => join(e)} onSubmit={() => submitCode(e)} />
          ))}
        </ul>
      )}
      {list.isSuccess && rooms!.length === 0 && !ownListed && (
        <div className="dk-none" data-material="pending">
          <b>No rooms to join right now.</b>
          <span>Rooms that people on this server open, or invite you to, show here.</span>
        </div>
      )}
      {list.isError && <p className="dk-note" role="alert">Could not load the rooms.</p>}
    </section>
  )
}

/** `?do=create` opens the name field, `?do=join` puts the cursor in the code field (the header menu links here). */
function Hero() {
  const [params, setParams] = useSearchParams()
  const want = params.get('do')
  const [open, setOpen] = useDraft<'join' | 'create' | null>('browse/open', null)
  const creating = open === 'create' || want === 'create'
  const clear = useClearDraft()
  const code = useJoinByCode()
  const field = useRef<HTMLInputElement>(null)
  const openCreate = useEffectEvent(() => setOpen('create'))
  useEffect(() => {
    if (!want) return
    if (want === 'join') field.current?.focus()
    if (want === 'create') openCreate()
    setParams((p) => { p.delete('do'); return p }, { replace: true })
  }, [want, setParams])
  return (
    <div className="dk-hero" data-material="panel">
      <h1>Watch Party</h1>
      <p>Watch a title with other people on this server. Play, pause and seek stay in step for everyone in the room.</p>
      <div className="dk-acts">
        {creating
          ? <CreateRoomField onCancel={() => { setOpen(null); clear('create') }} />
          : <button type="button" className="btn primary" onClick={() => setOpen('create')}><AddIcon />Create room</button>}
        <span className="dk-or">or</span>
        <form className="dk-code" data-material="control" onSubmit={(ev) => { ev.preventDefault(); if (code.canSubmit) void code.submit() }}>
          <TextInput ref={field} aria-label="Join with a code" placeholder="Join with a code" value={code.typed} autoComplete="off" onChange={(ev) => code.change(ev.target.value)} />
          <button type="submit" className="btn" disabled={!code.canSubmit}>Join</button>
        </form>
      </div>
      {code.problem && <p className="dk-note" role="alert">{code.problem}</p>}
    </div>
  )
}

export function Lobby() {
  const session = useWatchPartySession()
  return (
    <div className="dk-lobby">
      <Farewell />
      {session.entered && <p className="dk-note" role="status">Joining…</p>}
      <Hero />
      <Rooms />
    </div>
  )
}
