// `#/watch-party/:code`: a link to a room. It shows the room, and joins on one tap.
import { useEffect, useEffectEvent, useState } from 'react'
import { useNavigate, useParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { ApiError } from '@kow/shared'
import { Frame } from '../search/SearchPages'
import { WATCH_PARTY_KEYS, previewWatchPartyRoom } from '../queries/watchParty'
import { joinErrorText } from './roster'
import { useWatchPartySession } from './session'
import { useWatchParty } from './useWatchParty'
import './WatchPartyWidget.css'

export function JoinPage() {
  const { code = '' } = useParams()
  const navigate = useNavigate()
  const session = useWatchPartySession()
  const watchParty = useWatchParty()
  const preview = useQuery({ queryKey: [...WATCH_PARTY_KEYS.preview, code], queryFn: () => previewWatchPartyRoom(code) })
  // An earlier answer stays in the cache when the next one fails: a person who was removed no longer sees the room.
  const room = preview.error instanceof ApiError && preview.error.code === 'removed' ? undefined : preview.data
  const trying = !!session.entered
  const [kept, setKept] = useState<string | null>(null)
  const error = watchParty?.error ?? null
  // The text of a failed join is kept here, because leaving the session clears the error in the room.
  const [seen, setSeen] = useState<string | null>(null)
  if (error !== seen) { setSeen(error); if (error) setKept(error) }
  const failure = error || kept ? joinErrorText(error ?? kept!) : preview.error ? joinErrorText(preview.error instanceof ApiError ? preview.error.code : 'unknown') : null
  // Once the room answers, the page is done: the player opens on top of it (WatchPartyBridge).
  const welcomed = !!watchParty?.room
  useEffect(() => { if (welcomed) void navigate('/', { replace: true }) }, [welcomed, navigate])
  // A failed join closes the socket; leave the session so the person can try again.
  const leave = useEffectEvent(() => session.exit())
  useEffect(() => { if (error) leave() }, [error])

  return (
    <Frame title="Join a Room">
      <div className="wp-enter" aria-live="polite">
        {preview.isPending && <p className="wp-note" role="status">Looking for the room…</p>}
        {failure && <p className="wp-note" role="alert">{failure}</p>}
        {room && (
          <section className="wp-view" aria-label={room.name}>
            <h2>{room.name}</h2>
            <p className="wp-title">{room.item?.title ?? 'No Title Yet'}</p>
            <p className="wp-note">{room.host.name} · {room.member_count} {room.member_count === 1 ? 'member' : 'members'}</p>
            {watchParty?.pending
              ? <p className="wp-note" role="status">Waiting for the host to share this title with you.</p>
              : <button type="button" className="btn primary" disabled={trying && !error} onClick={() => { setKept(null); session.enter({ id: room.id, code }) }}>{trying && !error ? 'Joining…' : 'Join Room'}</button>}
          </section>
        )}
        <button type="button" className="btn" onClick={() => { session.exit(); void navigate('/') }}>Back to Home</button>
      </div>
    </Frame>
  )
}
