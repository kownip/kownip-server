import { useEffect, useState, type ReactNode, type Ref } from 'react'
import { MovieIcon, OpenPlayerIcon } from '@kow/shared'
import { isHostLike, findMe, hostOf, noTitle, positionNow, stateLine } from '../roster'
import { Still, useRoomTitle } from '../roomTitle'
import { stamp } from '../../player/time'
import { useWatchParty } from '../useWatchParty'

/** Moves the clock on once a second while the room plays, so the time keeps counting. */
export function useServerNow(): number {
  const watchParty = useWatchParty()
  const [now, setNow] = useState(() => watchParty?.serverNow() ?? 0)
  const playing = watchParty?.room?.phase === 'playing'
  useEffect(() => {
    if (!watchParty) return
    const tick = () => setNow(watchParty.serverNow())
    tick()
    if (!playing) return
    const t = window.setInterval(tick, 1000)
    return () => window.clearInterval(t)
  }, [watchParty, playing])
  return now
}

const PHASE_WORD = { playing: 'Playing', paused: 'Paused', waiting: 'Waiting', ended: 'Ended', idle: 'No title' } as const

/** An icon button of the panel: its name is the tooltip and the accessible name. */
export function IconAct({ label, onClick, tone, disabled, children, ref }: { label: string; onClick: () => void; tone?: 'danger'; disabled?: boolean; children: ReactNode; ref?: Ref<HTMLButtonElement> }) {
  return <button ref={ref} type="button" className="icon-btn wp-act" data-tone={tone} aria-label={label} title={label} disabled={disabled} onClick={onClick}>{children}</button>
}

/** What the room's title does now: the word for its state, the place in it and its length (seconds; 0 = not known). */
export function useNowState() {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const title = useRoomTitle()
  const now = useServerNow()
  const at = positionNow(room, now)
  const length = title.info?.durationMs ? title.info.durationMs / 1000 : 0
  const word = !watchParty.connected ? 'Reconnecting…' : room.phase === 'waiting' ? stateLine(room, watchParty.members, now) : PHASE_WORD[room.phase]
  return { title, word, length, shown: length ? Math.min(at, length) : at }
}

/** How much of the title has played, as a line. */
export function Progress({ shown, length }: { shown: number; length: number }) {
  return <span className="wp-progress" aria-hidden="true"><i style={{ width: `${length ? (shown / length) * 100 : 0}%` }} /></span>
}

export function NowPlaying({ onOpen }: { onOpen?: () => void }) {
  const { title, word, length, shown } = useNowState()
  const parts = title.parts
  const line = parts?.season !== undefined ? [`S${parts.season}`, `E${parts.episode}`, parts.episodeTitle].filter(Boolean).join(' · ') : null
  return (
    // The whole card opens the player; the icon button is the way in for the keyboard.
    <div className="wp-now" data-material="well" data-open={onOpen ? '' : undefined} onClick={onOpen} role="presentation">
      <Still srcs={title.info?.stills} className="wp-now-still" />
      <div className="wp-now-main">
        <span className="wp-now-label" role="status">Now playing · {word}</span>
        <b className="wp-now-show">{parts?.show ?? title.ref?.title ?? ''}</b>
        {line && <span className="wp-now-ep">{line}</span>}
      </div>
      {onOpen && <IconAct label="Open player" onClick={() => onOpen()}><OpenPlayerIcon /></IconAct>}
      <div className="wp-now-bar">
        <Progress shown={shown} length={length} />
        <span className="wp-now-times"><span>{stamp(shown)}</span>{length > 0 && <span>{stamp(Math.max(0, length - shown))} left</span>}</span>
      </div>
    </div>
  )
}

export function NoTitle({ hostLike }: { hostLike: boolean }) {
  const watchParty = useWatchParty()!
  const host = hostOf(watchParty.room!, watchParty.members)
  return (
    <div className="wp-empty" data-material="pending">
      <span className="wp-empty-icon" aria-hidden="true"><MovieIcon /></span>
      <b>No title yet</b>
      {watchParty.stoppedBy && <span className="wp-note-small" role="status">{watchParty.stoppedBy} stopped the video</span>}
      <span className="wp-hint">{hostLike ? 'Play any title to watch it here.' : `${host?.name ?? 'The host'} picks what to watch.`}</span>
    </div>
  )
}

/** Now Playing, or the empty frame with no title. `onOpen` opens the player from the card. */
export function RoomNow({ onOpen }: { onOpen?: () => void }) {
  const watchParty = useWatchParty()!
  const room = watchParty.room!
  const like = isHostLike(room, findMe(watchParty.members, watchParty.memberId))
  return noTitle(room) ? <NoTitle hostLike={like} /> : <NowPlaying onOpen={onOpen} />
}
