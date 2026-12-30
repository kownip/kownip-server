// The one owner of the player's video element: the engine, the media events, the commands and the saved progress.
// React reads it with useSyncExternalStore and calls its methods. Every timer and listener it starts ends in dispose().
import { ApiError, getConfig, untilAnswer } from '@kow/shared'
import type { PlaybackReport, Quality, requestPlayback } from '../../title/playback'
import { fileOfPick, type AudioPick, type SubtitlePick } from '../../title/picks'
import { attachPlayback } from '../engine'
import { mediaFailure, type PlaybackFailure } from '../mediaError'
import { PREPARING_TEXT, PrepareAborted, startWhenPrepared } from '../preparing'
import { UNAVAILABLE, startFailure } from '../startFailure'
import type { ItemKind } from '../sourceUnavailable'
import { absoluteSegments, type SubtitleSegments } from '../subtitles/feed'
import type { NextEpisode, SkippedEpisode } from '../upNext'
import { isFinalCredits, segmentEnd, skippableAt, type PlaybackSegment } from '../segments'
import { elementMs, roomMs, timelineOffsetMs } from '../timelineOffset'
import { sampleScrim } from './scrimSampler'
import { seekTo } from '../time'
import type { Origin, RoomSync } from '../transport'

const SAVE_EVERY = 10 // seconds of played time between two saves
const SEEK_SAVE_MS = 400 // a seek is saved once no other follows it for this long (a held arrow key, a drag)
const WATCHED = 1 // seconds of play that a room's warm-up of the element never reaches
const TAIL = 1 // seconds; a place this near the end, or past it, is no place to start from
const MAX_STEP = 5 // seconds; a larger move between two timeupdates is not play
const STALLS = 2 // a conversion that stops to buffer this often within STALL_WINDOW does not keep up
const STALL_WINDOW = 60_000 // ms
const STALL_AFTER = 1 // seconds of play before a stop counts: a new place or stream fills its buffer first
const BACK_EVERY = 2000 // ms between two questions to a server that is away
const LOWEST = 480 // the smallest height moss converts to by itself

export type Phase = 'idle' | 'loading' | 'playing' | 'paused' | 'ended' | 'upnext' | 'missing'

/** What a stream is asked for: a new file, quality, audio or burned-in track is a new stream; a text track only swaps the
    subtitle. `fileId` is the file to play. It is unset until a choice or moss's answer names one; after the first
    answer it is the file that plays. */
export interface Choice {
  quality: Quality
  /** With the quality `auto`: the height of a conversion that did not keep up. The stream is lower. */
  below?: number
  subtitle: SubtitlePick | undefined
  audio: AudioPick | undefined
  fileId?: string
}

/** The subtitle moss chose, in segments: words (ass, vtt) or pictures (pgs). */
export interface ShownSubtitle { format: 'ass' | 'pgs' | 'vtt'; segments?: SubtitleSegments }

type Processing = 'direct' | 'remux' | 'transcode'
export interface StreamMode {
  mode: Processing
  reason?: string
  /** The conversion is lower than the file, so that the server keeps up. */
  lowered?: boolean
  processing?: { video?: Processing; audio?: Processing }
  /** The file moss chose, and the form it sends it in. */
  fileId?: string
  protocol?: string
  packager?: string
}

type Answer = Awaited<ReturnType<typeof requestPlayback>>

const burnOf = (p: SubtitlePick | undefined) => (p && 'burn' in p ? p.burn : undefined)
const sameAudio = (a: AudioPick | undefined, b: AudioPick | undefined) => JSON.stringify(a) === JSON.stringify(b)
const sameChoice = (a: Choice, b: Choice) => a.fileId === b.fileId && a.quality === b.quality && a.below === b.below && sameAudio(a.audio, b.audio) && JSON.stringify(a.subtitle) === JSON.stringify(b.subtitle)
/** Forces a conversion: `auto` and `original` play the file as it is when they can. */
const isPreset = (q: Quality) => q !== undefined && q !== 'auto' && q !== 'original'
/** One file per choice: the file named, else the file of a track pick. A track pick of another file is removed, because
    a track number belongs to its file. */
const oneFile = (c: Choice): Choice => {
  const fileId = c.fileId ?? fileOfPick(c.subtitle) ?? fileOfPick(c.audio)
  if (fileId === undefined) return c
  const other = (pick: AudioPick | SubtitlePick | undefined) => { const f = fileOfPick(pick); return f !== undefined && f !== fileId }
  return { ...c, fileId, audio: other(c.audio) ? undefined : c.audio, subtitle: other(c.subtitle) ? undefined : c.subtitle }
}

export interface PlayerState {
  readonly phase: Phase
  /** The video's own `play` came, and no `pause` since. */
  readonly playing: boolean
  readonly waiting: boolean
  /** A seek is under way. */
  readonly seeking: boolean
  /** The first picture has arrived. */
  readonly started: boolean
  /** The number of `playing` events: the picture moved. */
  readonly rolls: number
  readonly ended: boolean
  /** The episode moss says follows, and when there is none, the first later one that has no file. */
  readonly next: NextEpisode | null
  readonly nextMissing: SkippedEpisode | null
  /** The viewer turned the next episode down; the next play clears it. */
  readonly nextDeclined: boolean
  readonly volume: number
  readonly muted: boolean
  readonly failed: PlaybackFailure | undefined
  /** moss answered `preparing`: the file's first probe still runs. */
  readonly preparing: boolean
  /** The viewer's choice; until they pick, their saved settings decide. */
  readonly choice: Choice
  /** moss declined the file as it is: only converted streams are offered. */
  readonly noOriginal: boolean
  /** How moss serves the loaded stream. */
  readonly stream: StreamMode | undefined
  /** The audio track moss chose for the loaded stream. */
  readonly activeAudio: number
  /** The subtitle moss chose (null: none), and the number of the track that shows (0: none). */
  readonly subtitle: ShownSubtitle | null
  readonly activeSub: number
  /** The skip segments of the loaded file, in time order. */
  readonly segments: readonly PlaybackSegment[]
  /** The segment with a skip button that plays now (one of `segments`), or null. */
  readonly segment: PlaybackSegment | null
}

export interface Timeline {
  readonly time: number
  readonly length: number
  /** The end of the last buffered range. */
  readonly buffered: number
}

export interface PlayerOptions {
  /** Where the stream starts, in ms. Left out: at the place that moss has saved for the viewer. */
  startMs?: number
  /** Asks moss for a stream. `room`: the Watch Party room that plays the title. */
  fetch(choice: Choice & { room?: string }): Promise<Answer>
  /** What the title is, for the words of a failure. */
  kindOf(): Promise<ItemKind>
  /** The server has no acquisition, so a file that is not on disk cannot play. */
  onDemandOff?(): boolean
  /** After a stream broke: is the title gone, or out of the person's reach, since it started? */
  gone?(): Promise<boolean>
  /** Resolves when the server answers. While it is away, a stream that broke waits for that, and is then asked for again. */
  back?(): Promise<unknown>
  /** Saves the position. Called only with a known duration. */
  save(positionMs: number, durationMs: number): void
  /** A short message for the viewer. */
  notify(text: string): void
  /** Tells moss what the player saw in a session. Fire and forget: the controller ignores how it ends. */
  report?(session: string, report: PlaybackReport): Promise<unknown> | void
  /** Tells moss the player stopped a session. Fire and forget. */
  stop?(session: string): unknown
}

const MEDIA_EVENTS = ['loadedmetadata', 'timeupdate', 'loadeddata', 'play', 'pause', 'ended', 'volumechange', 'waiting', 'seeking', 'seeked', 'playing', 'canplay', 'error'] as const

// The next episode is offered at the end of the file, or from the start of the final credits block (autoplay waits for
// it). With nothing to start, the "not in your library" note waits for the end.
const phaseOf = (s: Omit<PlayerState, 'phase'>, src: string | undefined, upNext: boolean): Phase => {
  if (!src) return 'idle'
  if (!s.started) return 'loading'
  const offer = upNext && !s.nextDeclined
  if (offer && s.next && (s.ended || isFinalCredits(s.segment))) return 'upnext'
  if (s.ended) return offer && !s.next && s.nextMissing ? 'missing' : 'ended'
  return s.playing ? 'playing' : 'paused'
}

export class PlayerController implements EventListenerObject {
  private el: HTMLVideoElement | null = null
  private state: PlayerState
  private line: Timeline = { time: 0, length: 0, buffered: 0 }
  private readonly listeners = new Set<() => void>()
  private off: AbortController | null = null
  private src: string | undefined
  private placed = false // the loaded stream is at its position (its metadata came)
  private detachEngine: (() => void) | null = null
  private sync: RoomSync | null = null // the room that drives the element
  private handoff: { at: number; play: boolean } | null = null
  private resumeAfterHold = true
  private saving = true
  private room: string | undefined
  private seekSave: ReturnType<typeof setTimeout> | undefined
  private played = 0 // seconds played since the last save
  private watched = 0 // seconds played in all
  private untouched = false // a room moved the element, and the viewer has not watched or sought yet: their saved place stays
  private toStart = false // the player itself seeks to the beginning
  private lastTime: number | undefined
  private startMs: number | undefined // where the player was opened; unset: at the saved place
  private steady = 0 // seconds played since the last stop, seek or new stream
  private stalls: number[] = [] // when the conversion stopped to buffer
  private savedMs = 0 // the saved place, from the first answer
  private begun = false // the saved choices are in: streams may be asked for
  private applied: Choice | null = null // what the loaded stream was asked for
  private stopRequest: AbortController | null = null
  private wantSub: number | undefined // the track the viewer picked, to tell when moss chose another
  private wantAudio: number | undefined
  private upNext = false // the end of the file offers the next episode here (not in a room)
  private parked: { at: number; play: boolean } | null = null // where the stream was when the page went away
  private session: string | undefined // the playback session of the loaded stream
  private reported: string | undefined // the session whose failure was reported: one report for each
  private reportFailure: ((reason: string) => void) | undefined
  private rate = 1
  private endWait: (() => void) | null = null // the server is away, and is asked until it answers
  private renewed = false // the player asked for this stream by itself, and it has no picture yet
  private scrimHost: HTMLElement | null = null
  private stopScrim: (() => void) | null = null

  constructor(private readonly options: PlayerOptions) {
    this.startMs = options.startMs
    this.state = {
      phase: 'idle', playing: false, waiting: true, seeking: false, started: false, rolls: 0, ended: false, next: null, nextMissing: null, nextDeclined: false, volume: 1, muted: false, failed: undefined,
      preparing: false, choice: { quality: 'auto', subtitle: undefined, audio: undefined }, noOriginal: false, stream: undefined, activeAudio: 0, subtitle: null, activeSub: 0,
      segments: [], segment: null,
    }
  }

  // Reading

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  /** A stable object: a new one only when a value changes. */
  readonly snapshot = (): PlayerState => this.state

  /** The position, apart from the state: it changes at every timeupdate. */
  readonly timeline = (): Timeline => this.line

  get paused(): boolean { return this.el?.paused ?? true }

  private set(patch: Partial<PlayerState>): void {
    const next = { ...this.state, ...patch }
    next.phase = phaseOf(next, this.src, this.upNext)
    if ((Object.keys(next) as (keyof PlayerState)[]).every((k) => next[k] === this.state[k])) return
    this.state = next
    this.emit()
  }

  private setLine(patch: Partial<Timeline>): void {
    const next = { ...this.line, ...patch }
    if (next.time === this.line.time && next.length === this.line.length && next.buffered === this.line.buffered) return
    this.line = next
    this.emit()
  }

  private emit(): void {
    for (const l of this.listeners) l()
  }

  // The element

  /** Binds the element and starts listening. Called again after dispose() (React's strict mode mounts twice). */
  start(el: HTMLVideoElement): void {
    this.dispose()
    this.el = el
    this.off = new AbortController()
    const { signal } = this.off
    for (const t of MEDIA_EVENTS) el.addEventListener(t, this, { signal })
    // A phone can drop a hidden page without another event, so hiding it counts as leaving.
    document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'hidden') this.save() }, { signal })
    window.addEventListener('pagehide', () => this.leavePage(), { signal })
    window.addEventListener('pageshow', (e) => { if (e.persisted) this.comeBack() }, { signal })
    el.muted = this.state.muted
    this.setRate(this.rate)
    if (this.src) this.attach(this.src)
    this.request()
  }

  /** The page closes, reloads or goes to another address: nobody plays this stream any more. moss learns it now, with a request
      that the browser finishes without the page. A paused player sends no requests, so moss cannot see the difference by itself,
      and the file's transcodes run on while the session is listed. A page that is only hidden (another tab, a phone in the
      pocket) can play on, so `visibilitychange` does not do this. */
  private leavePage(): void {
    this.save()
    if (this.el && this.src) this.parked ??= this.handoff ?? { at: this.placed ? this.el.currentTime : this.startsAt(), play: !this.el.paused }
    this.stopRequest?.abort()
    this.endSession(this.session)
    this.session = undefined
    this.applied = null
  }

  /** The browser shows the page again from its back-forward cache, with a stream that has no session: ask for a new one, which
      goes on where the old one was. */
  private comeBack(): void {
    if (this.begun) this.retry()
  }

  /** Ends every listener and timer and drops the stream. */
  dispose(): void {
    this.off?.abort()
    this.off = null
    clearTimeout(this.seekSave)
    this.seekSave = undefined
    this.stopRequest?.abort()
    this.stopRequest = null
    this.endWait?.()
    // The player closes: its session ends. Started again (strict mode), it asks for a new stream.
    this.endSession(this.session)
    this.session = undefined
    this.applied = null
    if (this.state.preparing) this.set({ preparing: false })
    this.scrim(null)
    this.detachSync()
    this.detachEngine?.()
    this.detachEngine = null
    this.el = null
  }

  handleEvent(e: Event): void {
    const el = this.el
    if (!el) return
    switch (e.type) {
      case 'loadedmetadata': {
        this.placed = true
        this.setLine({ length: el.duration })
        this.findSegment()
        const lost = this.dropLostStart(el.duration)
        const at = this.startsAt()
        const h = this.handoff
        this.handoff = null
        // HLS.js still goes to a place that was dropped, unless a seek tells it another one: also to 0.
        if (at > 0 || lost) this.seek(at, 'auto')
        if (h?.play) void this.play('auto').catch(() => {})
        break
      }
      case 'timeupdate': {
        const t = el.currentTime
        const b = el.buffered
        this.setLine({ time: t, buffered: b.length ? b.end(b.length - 1) : 0 })
        if (!el.paused && !el.seeking && this.lastTime !== undefined) {
          const step = t - this.lastTime
          if (step > 0 && step < MAX_STEP) {
            this.played += step
            this.watched += step
            this.steady += step
            if (this.watched >= WATCHED) this.untouched = false
          }
        }
        this.lastTime = t
        this.findSegment()
        if (this.played >= SAVE_EVERY) this.save()
        break
      }
      case 'loadeddata': this.renewed = false; this.set({ started: true }); break
      // Playing again after the end offers the next episode again. A pause and play inside the final credits does not: the
      // viewer said no to this block (findSegment clears the no when the position leaves it).
      case 'play': this.lastTime = el.currentTime; this.set({ playing: true, ended: false, ...(this.state.ended ? { nextDeclined: false } : {}) }); break
      case 'pause': this.set({ playing: false }); this.save(); break
      case 'ended': this.set({ ended: true }); break
      case 'volumechange': this.set({ volume: el.volume }); break
      case 'waiting': this.set({ waiting: true }); this.stalled(el); break
      case 'seeking': this.lastTime = undefined; this.steady = 0; this.set({ seeking: true }); break
      case 'seeked':
        this.lastTime = el.currentTime
        this.set({ seeking: false })
        clearTimeout(this.seekSave)
        this.seekSave = undefined
        // The player's own way to the beginning is no news: it must not take the place that is saved, or the watched mark.
        if (el.currentTime || !this.toStart) this.seekSave = setTimeout(() => this.save(), SEEK_SAVE_MS)
        this.toStart = false
        break
      case 'playing': this.set({ waiting: false, seeking: false, started: true, rolls: this.state.rolls + 1 }); break
      case 'canplay': this.set({ waiting: false }); break
      case 'error': this.fail(mediaFailure(el.error)); break
    }
  }

  /** The picture ran out. A conversion of the quality `auto` that does this again and again is slower than the film, so
      the player asks for a lower one. It never goes back up in the same play: the server did not get faster. */
  private stalled(el: HTMLVideoElement): void {
    const { choice, stream } = this.state
    const counts = !el.paused && !el.seeking && this.steady >= STALL_AFTER
    this.steady = 0
    if (!counts || choice.quality !== 'auto' || stream?.processing?.video !== 'transcode') return
    const now = Date.now()
    this.stalls = [...this.stalls.filter((at) => now - at < STALL_WINDOW), now]
    if (this.stalls.length < STALLS || el.videoHeight <= LOWEST) return
    this.stalls = []
    this.choose({ below: el.videoHeight })
  }

  // The stream

  /** The saved choices are in: asks for the first stream. `quality`, `audio`, `subtitle` and `fileId` replace the choice
      where given. */
  begin(saved: Partial<Choice>): void {
    if (this.begun) return
    this.begun = true
    const c = this.state.choice
    this.set({ choice: oneFile({ quality: saved.quality ?? c.quality, audio: saved.audio ?? c.audio, subtitle: saved.subtitle ?? c.subtitle, fileId: saved.fileId ?? c.fileId }) })
    this.request()
  }

  /** The page asked to play a file, or tracks of a file: a pick it leaves out of that file is removed. */
  setFile(fileId: string, picks: { audio?: AudioPick; subtitle?: SubtitlePick } = {}): void {
    this.choose({ fileId, ...(picks.audio ? { audio: picks.audio } : {}), ...(picks.subtitle ? { subtitle: picks.subtitle } : {}) })
  }

  setQuality(quality: Quality): void {
    this.choose({ quality, below: undefined })
  }

  /** `want`: the track number the viewer picked, to say so when moss shows another one. */
  setSubtitle(subtitle: SubtitlePick | undefined, want?: number): void {
    this.wantSub = want
    this.choose({ subtitle })
  }

  /** A track pick is the track moss must serve: the viewer is told when the answer carries another one. */
  setAudio(audio: AudioPick | undefined): void {
    this.wantAudio = audio && 'track' in audio ? audio.track : undefined
    this.choose({ audio })
  }

  private choose(patch: Partial<Choice>): void {
    const was = this.state.choice
    const choice = oneFile({ ...was, ...patch })
    if (was.fileId !== undefined && choice.fileId !== was.fileId) choice.below = undefined // it was another file's
    if (sameChoice(choice, was)) return
    this.set({ choice })
    this.request()
  }

  /** Asks moss for the stream of the choice, unless the loaded one has it. A new request ends the one before. */
  private request(): void {
    const was = this.applied
    const c = this.state.choice
    if (!this.begun || !this.off || (was && sameChoice(was, c))) return
    this.stopRequest?.abort()
    const stop = new AbortController()
    this.stopRequest = stop
    this.set({ preparing: false })
    let told = false
    // An answer that comes after the player closed, or after a newer request: nobody plays it, so its session ends.
    const unused = (res: Answer) => this.endSession(res.session_id)
    startWhenPrepared(() => this.options.fetch(this.room ? { ...c, room: this.room } : c), stop.signal, () => {
      this.set({ preparing: true })
      if (was && !told) this.options.notify(PREPARING_TEXT) // a stream already plays: the loading screen is not up
      told = true
    }, unused).then((res) => { if (stop.signal.aborted) unused(res); else this.answer(res, c, was) }).catch((err) => {
      if (stop.signal.aborted || err instanceof PrepareAborted) return
      this.refused(err, c, was, stop.signal) // also an answer that cannot be used
    })
  }

  private answer(res: Answer, asked: Choice, was: Choice | null): void {
    this.set({ preparing: false })
    if (!was) this.savedMs = res.resume_position_ms ?? 0
    let c = asked
    // A first stream at a saved preset that comes back as the file itself: the server has transcoding off. Show Original.
    if (!was && !this.state.noOriginal && isPreset(c.quality) && res.mode === 'remux') {
      c = { ...c, quality: 'original' }
      this.set({ choice: { ...this.state.choice, quality: 'original' } })
    }
    const restream = !was || was.fileId !== (c.fileId ?? was.fileId) || was.quality !== c.quality || was.below !== c.below || !sameAudio(was.audio, c.audio) || burnOf(was.subtitle) !== burnOf(c.subtitle)
    // With transcoding off the server plays the file as it is whatever was asked; keep the stream that is loaded.
    if (was && was.quality !== c.quality && isPreset(c.quality) && res.mode === 'remux') {
      this.endSession(res.session_id) // the new stream is not used
      this.set({ choice: { ...this.state.choice, quality: was.quality } })
      this.options.notify("This server can't change the quality")
      return
    }
    // From here on every request names the file that plays: moss may pick another one once more files are probed.
    if (c.fileId !== res.file_id) {
      c = oneFile({ ...c, fileId: res.file_id })
      this.set({ choice: oneFile({ ...this.state.choice, fileId: res.file_id }) })
    }
    this.applied = c
    if (this.wantAudio && this.wantAudio !== res.tracks.audio) this.options.notify('The server chose another audio track')
    this.wantAudio = undefined
    const base = getConfig().apiBase
    const s = res.subtitle
    const shown = res.tracks.subtitle ?? burnOf(c.subtitle) ?? 0
    if (this.wantSub && this.wantSub !== shown && burnOf(c.subtitle) === undefined) this.options.notify(shown ? 'The server chose another subtitle track' : 'The server has no subtitles it can show for that track')
    this.wantSub = undefined
    this.set({
      activeAudio: res.tracks.audio,
      stream: { mode: res.mode, reason: res.transcode_reason, lowered: res.lowered_for_speed, processing: res.processing, fileId: res.file_id, protocol: res.protocol, packager: res.packager },
      subtitle: !s ? null : { format: s.format, segments: s.segments && absoluteSegments(s.segments, base) },
      activeSub: shown,
      next: res.next_episode,
      nextMissing: res.next_missing,
      segments: res.segments,
    })
    this.findSegment()
    // Only the loaded stream's session stays open: a replaced stream's, or a new one that is not loaded, ends.
    if (restream) {
      this.endSession(this.session)
      this.session = res.session_id || undefined // the session that failures and the stop belong to
      this.load(`${base}${res.url}`, !!was) // a new stream supersedes the error on the old one
    } else {
      this.endSession(res.session_id)
    }
  }

  /** Tells moss that a session ended. Fire and forget: a stop never disturbs playback. */
  private endSession(id: string | undefined): void {
    if (!id) return
    try { void Promise.resolve(this.options.stop?.(id)).catch(() => {}) } catch { /* a stop never disturbs playback */ }
  }

  private refused(err: unknown, c: Choice, was: Choice | null, signal: AbortSignal): void {
    this.set({ preparing: false })
    if (was) {
      this.wantAudio = undefined
      this.set({ choice: was })
      if (sameChoice({ ...c, below: was.below }, was)) return // only the player asked, by itself, and the picture goes on
      this.options.notify(err instanceof ApiError && err.code === 'transcode_busy' ? startFailure(err, undefined).message : was.quality !== c.quality ? "Couldn't change the quality" : !sameAudio(was.audio, c.audio) ? "Couldn't change the audio" : "Couldn't change the subtitles")
      return
    }
    const code = err instanceof ApiError ? err.code : undefined
    // Moss declined the file as it is: start a converted stream instead, and stop offering Original. If that is declined
    // too, the failure says why.
    if (code === 'cannot_play' && !isPreset(c.quality)) {
      this.set({ noOriginal: true })
      this.choose({ quality: '1080p' })
      return
    }
    const fail = (kind: ItemKind) => {
      const failed = startFailure(err, kind, this.options.onDemandOff?.())
      this.set({ failed })
      this.waitForServer(failed)
      this.reportFailure?.(failed.message)
    }
    // Only a lost source is named as an episode or a film.
    if (code === 'source_unavailable') void this.options.kindOf().then((kind) => { if (!signal.aborted) fail(kind) })
    else fail(undefined)
  }

  /** Shows a failure of the loaded stream, and tells moss once for the session. */
  private fail(failed: PlaybackFailure): void {
    this.set({ failed })
    this.waitForServer(failed)
    // A title that was removed while it played breaks its stream like a network problem does.
    // A member with only the room's pass (nothing is saved) never sees the title itself, so its 404 says nothing.
    if (this.saving) void this.options.gone?.().then((gone) => { if (gone && this.state.failed === failed) this.set({ failed: UNAVAILABLE }) })
    const session = this.session
    if (!session || this.reported === session) return
    this.reported = session
    const code = failed.details?.slice(0, 64)
    const report: PlaybackReport = { first_frame: this.state.started, error: { ...(code ? { code } : {}), message: failed.message.slice(0, 500) } }
    try { void Promise.resolve(this.options.report?.(session, report)).catch(() => {}) } catch { /* a report never disturbs playback */ }
  }

  /** Plays `src`. `keepPlace`: a new stream of the same title, which goes on where the old one was. */
  private load(src: string, keepPlace: boolean): void {
    const el = this.el
    if (this.parked) {
      this.handoff = this.parked
      this.parked = null
    } else if (keepPlace && el) {
      // A stream that is replaced before its metadata came has no position yet: the new one takes over where it would start.
      if (this.placed) this.handoff = { at: el.currentTime, play: !el.paused }
      else if (this.handoff) this.handoff.play ||= !el.paused
    }
    this.src = src
    this.endWait?.()
    this.set({ failed: undefined })
    if (el) this.attach(src)
  }

  private attach(src: string): void {
    this.placed = false
    this.steady = 0
    this.stalls = []
    this.detachEngine?.()
    this.detachEngine = attachPlayback(this.el!, src, this.startsAt(), (failed) => this.fail(failed))
  }

  /** Where the stream that loads begins, in seconds: where the one before it was, else where the player was opened. */
  private startsAt(): number {
    return this.handoff?.at ?? this.sync?.startsAt() ?? (this.startMs ?? this.savedMs) / 1000
  }

  /** An address can name a place that the title does not have (`?t=` past the end). The stream then starts at the saved place, else at the
      beginning: at the last picture it would end at once, and the title would count as watched. Returns true when that is so. */
  private dropLostStart(duration: number): boolean {
    if (this.handoff || this.sync?.startsAt() !== undefined) return false
    const lost = (ms: number) => ms > 0 && ms / 1000 > duration - TAIL
    if (!lost(this.startMs ?? this.savedMs)) return false
    this.startMs = lost(this.savedMs) ? 0 : undefined
    this.toStart = this.startsAt() === 0
    return true
  }

  /** What the player knows about the stream and the element, as lines of text for an issue sent to the admin. No
      signed query values: the stream is given by its path only. */
  diagnostics(): string[] {
    const s = this.state
    const el = this.el
    const lines: string[] = []
    if (s.failed) {
      lines.push(`failure: ${s.failed.message}`)
      if (s.failed.details) lines.push(`browser said: ${s.failed.details}`)
    }
    const c = s.choice
    const sub = !c.subtitle ? 'default' : JSON.stringify(c.subtitle)
    lines.push(`asked: quality ${c.quality}${c.below ? ` below ${c.below}` : ''}, audio ${!c.audio ? 'default' : 'track' in c.audio ? `track ${c.audio.track}` : c.audio.language}, subtitle ${sub}${s.noOriginal ? ', original declined' : ''}`)
    if (s.stream) {
      const p = s.stream.processing
      const parts = [`mode ${s.stream.mode}`]
      if (s.stream.reason) parts.push(`reason ${s.stream.reason}`)
      if (s.stream.lowered) parts.push('lowered for speed')
      if (p?.video) parts.push(`video ${p.video}`)
      if (p?.audio) parts.push(`audio ${p.audio}`)
      lines.push(`stream: ${parts.join(', ')}`)
      lines.push(`tracks: audio ${s.activeAudio}, subtitle ${s.activeSub}${s.subtitle ? ` (${s.subtitle.format})` : ''}`)
    } else {
      lines.push('stream: none was started')
    }
    if (this.src) {
      try {
        lines.push(`stream path: ${new URL(this.src, location.href).pathname}`)
      } catch {
        // An unreadable address says nothing useful.
      }
    }
    if (el) {
      const secs = (n: number) => (Number.isFinite(n) ? n.toFixed(1) : String(n))
      lines.push(`position: ${secs(el.currentTime)} s of ${secs(el.duration)} s, buffered to ${secs(this.line.buffered)} s`)
      lines.push(`element: ready state ${el.readyState}, network state ${el.networkState}, picture ${el.videoWidth}x${el.videoHeight}${el.paused ? ', paused' : ''}`)
      if (el.error) lines.push(`media error: ${el.error.code}${el.error.message ? ` ${el.error.message}` : ''}`)
    }
    lines.push(`started: ${s.started ? 'yes' : 'no'}, preparing: ${s.preparing ? 'yes' : 'no'}`)
    return lines
  }

  /** After a failure: asks for the stream again, with the ring until it plays. */
  retry(): void {
    this.endWait?.()
    // The new stream goes on where the broken one stood. In a room it goes on where the room is, and the room plays it.
    if (this.el && this.src && this.placed && this.sync?.startsAt() === undefined) this.parked ??= { at: this.el.currentTime, play: !this.sync && !this.el.paused }
    this.applied = null
    this.set({ failed: undefined, waiting: true })
    this.request()
  }

  /** The server is away: asks for the stream again as soon as it answers. A session that it does not know any more gets
      one new stream; when that one breaks before its first picture too, only the person tries again. */
  private waitForServer({ away }: PlaybackFailure): void {
    this.endWait?.()
    const { back } = this.options
    if (!away || !back || (away === 'forgotten' && this.renewed)) return
    this.endWait = untilAnswer(BACK_EVERY, () => back(), () => {
      this.retry()
      this.renewed = true
    })
  }

  // Skip segments

  /** The element's time and duration in ms on the stream timeline, where moss's segment times are. */
  private streamMs(): { at: number; duration: number } | null {
    const el = this.el
    if (!el) return null
    const off = timelineOffsetMs(el)
    return { at: roomMs(el.currentTime * 1000, off), duration: Number.isFinite(el.duration) ? roomMs(el.duration * 1000, off) : NaN }
  }

  private findSegment(): void {
    const now = this.streamMs()
    const segment = now ? skippableAt(this.state.segments, now.at, now.duration) : null
    // Leaving the final credits (a seek back, or on into a scene after them) clears a declined Up Next, so the block
    // offers it again. Running out at the end of the file is not leaving: the end keeps the no.
    const was = this.state.segment
    const left = isFinalCredits(was) && !isFinalCredits(segment) && !!now && now.at < now.duration && !this.state.ended
    this.set({ segment, ...(left ? { nextDeclined: false } : {}) })
  }

  /** Jumps to the end of the segment that plays now: the scene after a credits block, or the end of the file when the
      segment runs to it (`end_ms` null). A room seeks for everyone. */
  skipSegment(): void {
    const s = this.state.segment
    const now = this.streamMs()
    const el = this.el
    if (!s || !now || !el) return
    const end = segmentEnd(s, now.duration)
    if (!Number.isFinite(end)) return
    const to = elementMs(end, timelineOffsetMs(el)) / 1000
    this.seek(Number.isFinite(el.duration) ? Math.min(to, el.duration) : to, 'user')
    this.findSegment() // the button goes at once, not at the next timeupdate
  }

  // The room

  /** Lets a Watch Party room drive the element. While it drives, the viewer's commands go to the room first, and the
      player's own (`auto`) play, pause and seek do nothing: the room decides. Returns the call that ends it: the picture
      goes on as the room had it, and a paused one stays paused. */
  attachSync(sync: RoomSync): () => void {
    this.detachSync()
    this.sync = sync
    this.untouched = this.watched < WATCHED
    sync.attach(() => this.el)
    return () => {
      if (this.sync !== sync) return
      const plays = sync.release()
      this.detachSync()
      if (plays === undefined) return
      this.resumeAfterHold = plays // the page ends its loading screen again without the room
      if (this.el) this.set({ muted: this.el.muted }) // the browser refused the sound of the room's own play
    }
  }

  private detachSync(): void {
    this.sync?.attach(() => null)
    this.sync = null
  }

  // Commands

  /** Resolves with the element's own play(), unchanged. */
  play(origin: Origin): Promise<void> {
    if (this.sync) return origin === 'user' ? this.sync.userPlay() : Promise.resolve()
    return this.el!.play()
  }

  pause(origin: Origin): void {
    if (this.sync) { if (origin === 'user') this.sync.userPause() }
    else this.el?.pause()
  }

  /** A pause while the picture loads: a new stream that is still loading must not start either. */
  pauseLoading(): void {
    this.pause('user')
    if (this.handoff) this.handoff.play = false
  }

  toggle(): void {
    if (this.paused) void this.play('user')
    else this.pause('user')
  }

  seek(seconds: number, origin: Origin): void {
    if (origin === 'user') this.untouched = false
    if (this.sync) { if (origin === 'user') this.sync.userSeek(seconds) }
    else if (this.el) this.el.currentTime = seconds
    // The bar follows the time, which moves only at the next timeupdate: it stays where the viewer put it.
    if (origin === 'user') this.setLine({ time: seconds })
  }

  /** Moves by `by` seconds, kept inside the video. */
  skip(by: number): void {
    const el = this.el
    this.untouched = false
    if (this.sync) this.setLine({ time: this.sync.userSkip(by) })
    else if (el) {
      el.currentTime = seekTo(el.currentTime, by, el.duration)
      this.setLine({ time: el.currentTime })
    }
  }

  /** Holds the picture behind the loading screen, and remembers whether it was playing. */
  hold(): void {
    const el = this.el
    if (!el) return
    if (el.readyState > 0) this.resumeAfterHold = !el.paused
    this.pause('auto')
  }

  /** True when the end of the hold plays the picture again. */
  get resumes(): boolean { return this.resumeAfterHold }

  /** Ends the hold. Calls `held` when no `playing` event will follow: the play resolves but the picture stays paused (a
      paused room decides), or a room kept it playing. A browser that will not start the sound unasked starts the picture muted. */
  resume(held: () => void): void {
    const el = this.el
    if (!el || !this.resumeAfterHold) return
    if (!el.paused) {
      // A room drives the picture, so the hold did not stop it: it plays already, and no `playing` event will say so.
      if (this.sync) held()
      return
    }
    this.play('auto').then(() => { if (el.paused) held() }, (err: unknown) => {
      // A new stream (a quality picked at that moment) ends the play too, and starts by itself.
      if (!(err instanceof DOMException) || err.name !== 'NotAllowedError') return
      this.setMuted(true)
      void this.play('auto').catch(() => {})
    })
  }

  setMuted(muted: boolean): void {
    if (this.el) this.el.muted = muted
    this.set({ muted })
  }

  /** The state changes at once, as with `setMuted`: the volume slider is controlled, and a draw before `volumechange`
      would put its old value back. */
  setVolume(volume: number): void {
    if (!this.el) return
    this.el.volume = Math.min(1, Math.max(0, volume))
    this.set({ volume: this.el.volume })
  }

  get volume(): number { return this.el?.volume ?? 1 }

  /** The speed of this stream and of the ones that replace it: when an element loads, it goes back to its default rate. */
  setRate(rate: number): void {
    this.rate = rate
    if (!this.el) return
    this.el.defaultPlaybackRate = rate
    this.el.playbackRate = rate
  }

  /** What the page knows: whether progress is saved (not on a room pass), where a room hears that this player cannot
      play, and whether the end of the file offers the next episode here. */
  configure(c: { saving: boolean; reportFailure: ((reason: string) => void) | undefined; upNext: boolean; room?: string }): void {
    this.saving = c.saving
    this.room = c.room
    this.reportFailure = c.reportFailure
    if (c.upNext === this.upNext) return
    this.upNext = c.upNext
    this.set({})
  }

  declineNext(): void {
    this.set({ nextDeclined: true })
  }

  /** Shades each glass button in `host` from the picture behind it (`--pl-scrim`). Null stops it: call it with the
      player while its controls show. */
  scrim(host: HTMLElement | null): void {
    if (host === this.scrimHost) return
    this.stopScrim?.()
    this.stopScrim = null
    this.scrimHost = host
    if (host && this.el) this.stopScrim = sampleScrim(this.el, host)
  }

  // Progress


  /** Saves the position now. Position 0 counts only after a seek to it: a stream that has not started is at 0 too. A room's
      start (its warm-up and seeks) saves nothing: the place that the viewer had stays until they watch or seek. */
  save(): void {
    const el = this.el
    const sought = this.seekSave !== undefined
    clearTimeout(this.seekSave)
    this.seekSave = undefined
    this.played = 0
    if (!el || !this.saving || this.untouched || !el.duration || (!el.currentTime && !sought)) return
    this.options.save(Math.round(el.currentTime * 1000), Math.round(el.duration * 1000))
  }
}
