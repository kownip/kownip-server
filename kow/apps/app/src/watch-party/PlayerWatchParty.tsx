// What the room adds to the full player: who is here, what changed, the questions moss asks, and the waiting screen.
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { Avatar, ConfirmDialog, useCountdown, usePhone } from '@kow/shared'
import { useItemTitle } from '../queries/watchParty'
import { UP_NEXT_SECS, UpNextPill } from '../player/UpNextPrompt'
import type { EpisodeTarget } from '../player/upNext'
import { canControl, diffNotices, roomErrorText, type Snapshot, findMe, isHostLike, upNextSeconds, markOf, MARK_LABEL, shownMark, namesOf, promptQueue, joinNames, sameId, type PromptKind } from './roster'
import type { Member } from './protocol'
import { useWatchParty, type WatchParty } from './useWatchParty'
import './PlayerWatchParty.css'

const SHOWN = 4
const NOTICE_MS = 4000
const DRIFT_COUNTDOWN_S = 5

/** Decorative faces for the interactive Watch Party button in the player header. */
export function MemberFaces({ members, room }: { members: Member[]; room: NonNullable<WatchParty['room']> }) {
  const shown = members.slice(0, SHOWN)
  const more = members.length - shown.length
  return (
    <span className="wp-player-faces" aria-hidden="true">
      {shown.map((m) => {
        const mark = markOf(m, room)
        return (
          <span key={String(m.user_id)} className="pl-member" data-mark={mark === 'sync' || mark === 'ready' ? undefined : mark}>
            <Avatar name={m.name} />
          </span>
        )
      })}
      {more > 0 && <span className="pl-member pl-more">+{more}</span>}
    </span>
  )
}

/** One short line at a time for joins, leaves and play state, each gone after a few seconds. */
function Notices() {
  const watchParty = useWatchParty()
  const [line, setLine] = useState<{ text: string } | null>(null) // a new object for each notice: its time starts again
  const members = watchParty?.members
  const room = watchParty?.room ?? null
  const problem = watchParty?.problem
  // `not_shareable` answers the host's "Share with them" here; the title page shows the other answers to its own choice.
  const [answered, setAnswered] = useState<WatchParty['problem']>(null)
  if (problem && problem !== answered) {
    setAnswered(problem)
    const text = problem.code === 'not_shareable' ? roomErrorText(problem.code) : null
    if (text) setLine({ text })
  }
  const [last, setLast] = useState<Snapshot>({ members: members ?? [], room })
  if (members && (members !== last.members || room !== last.room)) {
    setLast({ members, room })
    const lines = diffNotices(last, { members, room }, watchParty?.userId ?? null)
    if (lines.length) setLine({ text: lines.join(' · ') })
  }
  useEffect(() => {
    if (!line) return
    const t = window.setTimeout(() => setLine(null), NOTICE_MS)
    return () => window.clearTimeout(t)
  }, [line])
  return line ? <div className="kow-glass kow-glass--toast pl-notice" data-material="toast" role="status">{line.text}</div> : null
}

function DriftPrompt({ watchParty }: { watchParty: WatchParty }) {
  // The first answer counts, the countdown's or the person's: the prompt can stay a moment after it.
  const [answered, setAnswered] = useState(false)
  const answer = (a: 'sync' | 'stay') => { if (!answered) { setAnswered(true); watchParty.answerPrompt(a) } }
  const left = useCountdown(DRIFT_COUNTDOWN_S, () => answer('sync'), !answered)
  const secs = Math.round(Math.abs(watchParty.drift ?? 0) / 1000)
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="You are out of sync">
      <p>You are {secs} s {watchParty.drift && watchParty.drift < 0 ? 'ahead of' : 'behind'} the room.</p>
      <div className="pl-prompt-row">
        <button type="button" className="btn primary" onClick={() => answer('sync')}>Sync now ({left})</button>
        <button type="button" className="btn" onClick={() => answer('stay')}>Stay here</button>
      </div>
    </div>
  )
}

function JoinPrompt({ watchParty }: { watchParty: WatchParty }) {
  const who = watchParty.joinPrompt ?? []
  const names = joinNames(who.map((m) => m.name))
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Someone joined">
      <p>{names} joined the room.</p>
      <div className="pl-prompt-row">
        <button type="button" className="btn primary" onClick={() => { who.forEach((m) => watchParty.send({ t: 'wait_for', user_id: m.user_id })); watchParty.dismissJoinPrompt() }}>Wait for them</button>
        <button type="button" className="btn" onClick={watchParty.dismissJoinPrompt}>Keep playing</button>
      </div>
    </div>
  )
}

/** The next episode starts in a few seconds. Anyone sees it; only who may control playback can answer. */
function NextPrompt({ watchParty, note, target }: { watchParty: WatchParty; note?: string; target?: EpisodeTarget }) {
  const room = watchParty.room!
  const me = findMe(watchParty)
  const [secs, setSecs] = useState(() => upNextSeconds(room, watchParty.serverNow()) ?? 0)
  const [totalSecs] = useState(() => Math.max(UP_NEXT_SECS, secs))
  useEffect(() => {
    const tick = () => setSecs(upNextSeconds(room, watchParty.serverNow()) ?? 0)
    tick()
    const t = window.setInterval(tick, 1000)
    return () => window.clearInterval(t)
  }, [room, watchParty])
  const may = canControl(room, me)
  // The room's next title comes from the queue or the suggestions: a movie as often as an episode.
  const title = useItemTitle(room.up_next?.item_id).data ?? undefined
  return (
    <UpNextPill secs={secs} totalSecs={totalSecs} target={target} title={title} label={target ? 'Next episode' : title ? `Up next: ${title}` : 'Up next'} note={note}
      disabled={!may && 'Only the host can do this'}
      onPlay={() => watchParty.send({ t: 'next_now' })}
      onCancel={() => watchParty.send({ t: 'cancel_next' })} />
  )
}

/** The room's Up Next countdown on the Watch Party page's player (the stage), with Play now and Cancel. */
export function StageUpNext() {
  const watchParty = useWatchParty()
  if (!watchParty?.room || watchParty.room.up_next?.at === undefined) return null
  return <NextPrompt watchParty={watchParty} />
}

/** This member is on their own after being out of sync for too long. Rejoin catches up with the room again. */
function CatchUpPrompt({ watchParty }: { watchParty: WatchParty }) {
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="On your own">
      <p>The room no longer waits for you.</p>
      <div className="pl-prompt-row">
        <button type="button" className="btn primary" onClick={() => watchParty.send({ t: 'rejoin_gate' })}>Rejoin the room</button>
      </div>
    </div>
  )
}

/** The host's question after choosing a title that some members cannot open: its words, and the answer to the room. */
function useItemQuestion(watchParty: WatchParty, prompt: NonNullable<WatchParty['sharePrompt']>) {
  const title = useItemTitle(prompt.item_id).data
  const names = joinNames(prompt.users.map((u) => u.name))
  return {
    text: <>{names || 'Some members'} can't access {title ? <i>{title}</i> : 'this title'}.</>,
    answer: (choice: 'share' | 'without' | 'stop') => { watchParty.send({ t: 'next_decision', choice }); watchParty.dismissSharePrompt() },
  }
}

function ItemSharePrompt({ watchParty }: { watchParty: WatchParty }) {
  const p = watchParty.sharePrompt!
  const { text, answer } = useItemQuestion(watchParty, p)
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Share this title">
      <p>{text}</p>
      <div className="pl-prompt-row">
        {p.shareable && <button type="button" className="btn primary" onClick={() => answer('share')}>Share with them</button>}
        <button type="button" className="btn" onClick={() => answer('without')}>Continue without them</button>
        <button type="button" className="btn" onClick={() => answer('stop')}>Cancel</button>
      </div>
    </div>
  )
}

function ItemShareDialog({ watchParty, prompt }: { watchParty: WatchParty; prompt: NonNullable<WatchParty['sharePrompt']> }) {
  const { text, answer } = useItemQuestion(watchParty, prompt)
  const without = 'Continue without them'
  return (
    <ConfirmDialog
      layer="page" title="Share this title" confirmLabel={prompt.shareable ? 'Share with them' : without}
      onConfirm={() => answer(prompt.shareable ? 'share' : 'without')} onCancel={() => answer('stop')}
      actions={prompt.shareable && <button type="button" className="btn" onClick={() => answer('without')}>{without}</button>}
    >
      {text}
    </ConfirmDialog>
  )
}

/** The same question on the pages, where the host picked the title. The room waits for the answer, and only the full
    player draws `PromptQueue`: without this, Play in a room with no title does nothing that the host can see. */
export function PageItemPrompt() {
  const watchParty = useWatchParty()
  const prompt = watchParty?.sharePrompt
  if (!watchParty?.room || prompt?.kind !== 'item' || !isHostLike(watchParty.room, findMe(watchParty))) return null
  return <ItemShareDialog watchParty={watchParty} prompt={prompt} />
}

function SharePrompt({ watchParty }: { watchParty: WatchParty }) {
  const p = watchParty.sharePrompt!
  const ids = p.users.map((u) => u.user_id)
  const names = joinNames(p.users.map((u) => u.name))
  const done = () => watchParty.dismissSharePrompt()
  if (p.kind === 'item') return <ItemSharePrompt watchParty={watchParty} />
  if (p.kind === 'next') {
    return (
      <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Next episode">
        <p>{names || 'Some members'} cannot see the next episode.</p>
        <div className="pl-prompt-row">
          {p.shareable && <button type="button" className="btn primary" onClick={() => { watchParty.send({ t: 'next_decision', choice: 'share' }); done() }}>Share it</button>}
          <button type="button" className="btn" onClick={() => { watchParty.send({ t: 'next_decision', choice: 'without' }); done() }}>Go without them</button>
          <button type="button" className="btn" onClick={() => { watchParty.send({ t: 'next_decision', choice: 'stop' }); done() }}>Stop here</button>
        </div>
      </div>
    )
  }
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label="Share this title">
      <p>{names || 'Someone'} wants to join and cannot see this title.</p>
      <div className="pl-prompt-row">
        {p.shareable && <button type="button" className="btn primary" onClick={() => { ids.forEach((id) => watchParty.send({ t: 'share_decision', user_id: id, allow: true })); done() }}>Share it</button>}
        <button type="button" className="btn" onClick={() => { ids.forEach((id) => watchParty.send({ t: 'share_decision', user_id: id, allow: false })); done() }}>Do not share</button>
      </div>
    </div>
  )
}

/** Prompts one at a time. Share and join questions go to the host or acting host; Up Next, catching up and drift go to everyone. */
export function PromptQueue({ watchParty, upNextNote, upNextTarget }: { watchParty: WatchParty; upNextNote?: string; upNextTarget?: EpisodeTarget }) {
  const me = findMe(watchParty)
  const like = !!watchParty.room && isHostLike(watchParty.room, me)
  const everyone: PromptKind[] = ['drift', 'next', 'catchup']
  const queue: PromptKind[] = promptQueue({
    ...watchParty,
    upNext: watchParty.room?.up_next?.at !== undefined,
    catchUp: me?.gate === 'catch_up',
  }).filter((k) => everyone.includes(k) || like)
  const first = queue[0]
  if (first === 'next') return <NextPrompt watchParty={watchParty} note={upNextNote} target={upNextTarget} />
  if (first === 'catchup') return <CatchUpPrompt watchParty={watchParty} />
  if (first === 'share') return <SharePrompt watchParty={watchParty} />
  if (first === 'join') return <JoinPrompt watchParty={watchParty} />
  if (first === 'drift') return <DriftPrompt watchParty={watchParty} />
  return null
}

/** Before the first title starts: who is ready and who is not, and a way to start without the others for everyone who may
    press Play. Not for a person who is alone in the room: it starts when their player has loaded. */
function StartScreen({ watchParty }: { watchParty: WatchParty }) {
  const room = watchParty.room!
  const people = watchParty.members.map((m) => ({ m, kind: shownMark(m, watchParty) })).filter((p) => p.kind === 'ready' || p.kind === 'not_ready')
  if (people.length < 2) return null
  return (
    <div className="kow-glass kow-glass--sheet pl-waiting" data-material="sheet" role="status">
      <p>{room.resume === false ? 'Paused before the start.' : 'Starts when everyone is ready.'}</p>
      <ul className="pl-ready" aria-label="Who is ready">
        {people.map(({ m, kind }) => <li key={String(m.user_id)}><span>{m.name}</span><span data-mark={kind}>{MARK_LABEL[kind]}</span></li>)}
      </ul>
      {canControl(room, findMe(watchParty)) && <button type="button" className="btn primary" onClick={() => watchParty.send({ t: 'resume_now' })}>Play now</button>}
    </div>
  )
}

/** Shown while the room waits on other members: who it waits for, and a way for the host to go on.
    Skipped when the room is only waiting on this device (the local buffering spinner already shows it). */
function WaitingScreen({ watchParty }: { watchParty: WatchParty }) {
  const room = watchParty.room!
  const me = findMe(watchParty)
  if (room.starting) return <StartScreen watchParty={watchParty} />
  const self = room.waiting_on.some((id) => sameId(id, watchParty.userId))
  if (self) return null
  const who = namesOf(room.waiting_on, watchParty.members)
  return (
    <div className="kow-glass kow-glass--sheet pl-waiting" data-material="sheet" role="status">
      <p>{who.length ? `Waiting for ${joinNames(who)}…` : 'Waiting…'}</p>
      {isHostLike(room, me) && <button type="button" className="btn primary" onClick={() => watchParty.send({ t: 'resume_now' })}>Resume now</button>}
    </div>
  )
}

/** Everything the room puts over the picture: anchored beneath the Watch Party pill on desktop, and centred in the upper
    middle of the screen on mobile so it never clips off the edge. Renders nothing when there is no room. */
/** `upNextNote`: which episodes before the room's next one are not in the library, from the stream's answer. */
export function PlayerWatchParty({ upNextNote, upNextTarget }: { upNextNote?: string; upNextTarget?: EpisodeTarget }) {
  const watchParty = useWatchParty()
  const phone = usePhone()
  const stack = useRef<HTMLDivElement>(null)
  const [at, setAt] = useState<CSSProperties>()

  useLayoutEffect(() => {
    if (phone) return
    const place = () => {
      const host = stack.current?.closest('.pl')
      const pill = host?.querySelector<HTMLElement>('.pl-head .wp-btn--player')
      if (!host || !pill) return
      const hr = host.getBoundingClientRect()
      const pr = pill.getBoundingClientRect()
      if (!hr.width || !pr.width) return
      const right = Math.max(12, Math.round(hr.right - pr.right))
      const maxWidth = Math.max(200, Math.round(hr.width - right - 12))
      setAt({
        top: Math.max(58, Math.round(pr.bottom - hr.top + 8)),
        right,
        maxWidth: Math.min(340, maxWidth),
      })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [phone, watchParty?.room, watchParty?.pending])

  if (!watchParty) return null
  const stackStyle = phone ? undefined : at
  if (watchParty.pending) {
    return (
      <div ref={stack} className="pl-watch-party-stack" style={stackStyle}>
        <div className="kow-glass kow-glass--sheet pl-waiting" data-material="sheet" role="status"><p>Waiting for the host to share this title with you.</p></div>
      </div>
    )
  }
  if (!watchParty.room) return null
  return (
    <div ref={stack} className="pl-watch-party-stack" style={stackStyle}>
      <Notices />
      {watchParty.room.phase === 'waiting' && <WaitingScreen watchParty={watchParty} />}
      <PromptQueue watchParty={watchParty} upNextNote={upNextNote} upNextTarget={upNextTarget} />
      {(watchParty.mutedFallback || watchParty.cannotSync) && (
        <button type="button" className="kow-glass kow-glass--toast pl-tap" data-material="toast" onClick={watchParty.userGesture}>
          {watchParty.cannotSync ? 'Tap to sync with the room' : 'Tap to unmute'}
        </button>
      )}
    </div>
  )
}
