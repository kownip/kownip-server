// What the room adds to the full player: who is here, what changed, the questions moss asks, and the waiting screen.
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useLocation } from 'react-router'
import { Avatar, ConfirmDialog, announce, useCountdown, usePhone } from '@kow/shared'
import { useItemTitle } from '../queries/watchParty'
import { UP_NEXT_SECS, UpNextPill } from '../player/UpNextPrompt'
import type { EpisodeTarget } from '../player/upNext'
import { canControl, diffNotices, roomErrorText, type Snapshot, findMe, isHostLike, upNextSeconds, markOf, MARK_LABEL, shownMark, namesOf, promptQueue, joinNames, sameId, type PromptKind } from './roster'
import type { Member } from './protocol'
import { useWatchPartySession } from './session'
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

type Answer = { label: string; send: () => void }

/** The question about people who cannot open a title, for the host: its words, and the answers. The first is the one to
    suggest, the last is the safe one. */
function useShareQuestion(watchParty: WatchParty, prompt: NonNullable<WatchParty['sharePrompt']>): { title: string; text: ReactNode; answers: Answer[] } {
  const title = useItemTitle(prompt.kind === 'next' ? undefined : prompt.item_id).data
  const names = joinNames(prompt.users.map((u) => u.name))
  const film = title ? <i>{title}</i> : 'this title'
  const next = (label: string, choice: 'share' | 'without' | 'stop'): Answer => ({ label, send: () => watchParty.send({ t: 'next_decision', choice }) })
  const join = (label: string, allow: boolean): Answer => ({ label, send: () => prompt.users.forEach((u) => watchParty.send({ t: 'share_decision', user_id: u.user_id, allow })) })
  const { title: name, text, share, others } = {
    item: { title: 'Share this title', text: <>{names || 'Some members'} can't access {film}.</>, share: next('Share with them', 'share'), others: [next('Continue without them', 'without'), next('Cancel', 'stop')] },
    next: { title: 'Next episode', text: <>{names || 'Some members'} cannot see the next episode.</>, share: next('Share it', 'share'), others: [next('Go without them', 'without'), next('Stop here', 'stop')] },
    join: { title: 'Share this title', text: <>{names || 'Someone'} wants to join and cannot see {film}.</>, share: join('Share it', true), others: [join('Do not share', false)] },
  }[prompt.kind]
  return { title: name, text, answers: prompt.shareable ? [share, ...others] : others }
}

function SharePrompt({ watchParty }: { watchParty: WatchParty }) {
  const { title, text, answers } = useShareQuestion(watchParty, watchParty.sharePrompt!)
  return (
    <div className="kow-glass kow-glass--sheet pl-prompt" data-material="sheet" role="alertdialog" aria-label={title}>
      <p>{text}</p>
      <div className="pl-prompt-row">
        {answers.map(({ label, send }, i) => (
          <button key={label} type="button" className={i === 0 && watchParty.sharePrompt!.shareable ? 'btn primary' : 'btn'} onClick={() => { send(); watchParty.dismissSharePrompt() }}>{label}</button>
        ))}
      </div>
    </div>
  )
}

function ShareDialog({ watchParty, prompt }: { watchParty: WatchParty; prompt: NonNullable<WatchParty['sharePrompt']> }) {
  const { title, text, answers } = useShareQuestion(watchParty, prompt)
  const give = (answer: Answer) => () => { answer.send(); watchParty.dismissSharePrompt() }
  const last = answers.at(-1)!
  const [first, ...more] = answers.slice(0, -1) // none: a person who asks to join, for a title that cannot be shared
  return (
    <ConfirmDialog
      layer="page" title={title} confirmLabel={first?.label ?? ''} hideConfirm={!first} onConfirm={first ? give(first) : () => {}} cancelLabel={last.label} onCancel={give(last)}
      actions={more.map((answer) => <button key={answer.label} type="button" className="btn" onClick={give(answer)}>{answer.label}</button>)}
    >
      {text}
    </ConfirmDialog>
  )
}

/** The same question on the pages: the room's own, where a host waits for people, and any other. The room or the person
    who wants to join waits for the answer, and only the full player draws `PromptQueue`. */
export function PageSharePrompt() {
  const watchParty = useWatchParty()
  const prompt = watchParty?.sharePrompt
  if (!watchParty?.room || !prompt || !isHostLike(watchParty.room, findMe(watchParty))) return null
  return <ShareDialog watchParty={watchParty} prompt={prompt} />
}

/** Says on any page why this person is out of the room (removed, or the room ended). The Watch Party page has the words
    in place. */
export function PageFarewell() {
  const { farewell } = useWatchPartySession()
  const { pathname } = useLocation()
  const shown = useRef(farewell)
  useEffect(() => {
    if (farewell && farewell !== shown.current && !pathname.startsWith('/watch-party')) announce(farewell)
    shown.current = farewell
  }, [farewell, pathname])
  return null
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
