// One message that a tester writes and has not sent: a new report, or a reply to a ticket. It is saved as it changes, on
// moss and (the text) in this browser, so a closed form, a reload, a crash or a lost connection loses nothing.
import { useEffect, useSyncExternalStore } from 'react'
import { ApiError, NetworkError, defineKeys, defineKey, describeError, onSessionEnd, readStored, writeStored } from '@kow/shared'
import { draftImageUrl, findSent, readDraft, removeDraftImage, saveDraft, sendDraft, uploadDraftImage } from '../queries/bugReports'
import { IMAGE_TYPES, MAX_IMAGE_BYTES, MAX_IMAGES, NEW_REPORT, NO_CONTEXT, type BugContext, type BugTicket } from './wire'

/** The text is saved this long after the last key. */
export const SAVE_AFTER_MS = 500
/** A save or an upload that did not reach the server is tried again after this long, and when the browser is online again. */
export const RETRY_MS = 3000

export interface Shot {
  key: string
  /** Its file name on moss, once it is there. */
  name?: string
  url: string
  /** How much of it is sent, 0 to 1. */
  progress?: number
  /** The last try did not reach the server. */
  waiting?: boolean
}

export type SaveState = 'idle' | 'saving' | 'saved' | 'retrying' | 'refused'

export interface DraftView {
  /** The saved draft has arrived, or the browser gave up waiting for it. Until then nothing is sent, and images wait. */
  ready: boolean
  text: string
  shots: Shot[]
  save: SaveState
  /** Why something was refused or not sent. */
  problem?: string
  sending: boolean
  /** The page the tester was on when they started. */
  page: string
}

/** The text in this browser. `saved` is false while moss does not have it. */
interface Mirror { text: string; context: BugContext; editedAt: number; saved: boolean }

const mirrorKey = defineKeys((id) => defineKey<Mirror | null>(`kownip.bugReports.draft.${id}`, null, (raw) => {
  const it = raw as Partial<Mirror> | null
  return it && typeof it.text === 'string' && typeof it.editedAt === 'number'
    ? { text: it.text, context: { ...NO_CONTEXT, ...it.context }, editedAt: it.editedAt, saved: it.saved === true }
    : undefined
}))

/** Worth another try without a change by the user: the server was not reached, or it failed. */
const passes = (error: unknown) => error instanceof NetworkError || (error instanceof ApiError && (error.status >= 500 || error.status === 429))

function why(error: unknown, fallback: string): string {
  if (error instanceof ApiError) {
    if (error.status === 404) return 'This report was deleted. Your text is still here.'
    if (error.code === 'unsupported_media_type') return 'That file is not a PNG, JPEG, WebP or GIF image.'
    if (error.code === 'issues_full') return 'There is no more room for bug reports. Delete some that are done, then try again.'
  }
  const said = describeError(error, fallback)
  return `${said.title}. ${said.message}`
}

const random = () => Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, '0')).join('')

export class DraftKeeper {
  private view: DraftView = { ready: false, text: '', shots: [], save: 'idle', sending: false, page: '' }
  private readonly watchers = new Set<() => void>()
  private readonly sentWatchers = new Set<(ticket: BugTicket) => void>()
  private readonly mirror
  private readonly editor = random()
  private context = NO_CONTEXT
  private version = ''
  private editedAt = 0
  /** moss does not have the text as it is now. */
  private dirty = false
  private loaded = false
  /** The text that the form showed when it began to wait for moss's draft. Typing goes on while it waits. */
  private base: Pick<Mirror, 'text' | 'editedAt' | 'saved'> = { text: '', editedAt: 0, saved: true }
  private stopped = false
  /** The text that the last `leave` sent, by its time. */
  private leftAt: number | undefined
  private timer = 0
  private syncing: Promise<void> | undefined
  /** Images that the user took out and moss still has. */
  private readonly removals = new Set<string>()
  /** The uploads, by key: each settles when its current try ends. */
  private readonly uploads = new Map<string, Promise<void>>()
  /** The draft that was sent with no answer, and its text: moss may have made a ticket of it. */
  private unconfirmed: { draft: string; text: string } | undefined
  /** Files that came before the form was ready. */
  private early: File[] = []

  constructor(userId: string, private readonly slot: string) {
    this.mirror = mirrorKey(`${userId}.${slot}`)
  }

  readonly read = () => this.view

  readonly watch = (fn: () => void) => {
    this.watchers.add(fn)
    return () => { this.watchers.delete(fn) }
  }

  /** Calls `fn` with the ticket each time this draft is sent. */
  onSent(fn: (ticket: BugTicket) => void) {
    this.sentWatchers.add(fn)
    return () => { this.sentWatchers.delete(fn) }
  }

  /** A form opens on the draft: gets what another device saved, unless this one holds something newer. */
  open() {
    if (!this.dirty && !this.view.sending && !this.unconfirmed && this.uploads.size === 0 && this.removals.size === 0) {
      this.loaded = false
      const here = readStored(this.mirror)
      if (here) this.take(here)
      this.base = { text: this.view.text, editedAt: this.editedAt, saved: !this.dirty }
      this.set({ ready: false })
    }
    this.retryNow()
  }

  /** Where the tester is. A draft that was started keeps the place where it was started. */
  place(context: BugContext) {
    if (!isEmpty(this.view)) return
    this.context = context
    this.set({})
  }

  /** The server's version, which can arrive after the form opened. */
  know(version: string) {
    this.version = version
  }

  setText(text: string) {
    this.set({ text, problem: undefined })
    this.touch()
  }

  addFiles(files: Iterable<File>) {
    if (!this.view.ready) {
      this.early.push(...files)
      return
    }
    let problem: string | undefined
    for (const file of files) {
      if (file.type && !IMAGE_TYPES.includes(file.type)) problem = `${file.name || 'The file'} is not a PNG, JPEG, WebP or GIF image.`
      else if (file.size > MAX_IMAGE_BYTES) problem = `${file.name || 'The image'} is larger than ${MAX_IMAGE_BYTES / 1024 / 1024} MB.`
      else if (this.view.shots.length >= MAX_IMAGES) problem = `A message holds at most ${MAX_IMAGES} images.`
      else {
        const shot: Shot = { key: random(), url: URL.createObjectURL(file), progress: 0 }
        this.set({ shots: [...this.view.shots, shot] })
        this.upload(shot.key, file)
      }
    }
    this.set({ problem })
  }

  removeShot(key: string) {
    const shot = this.view.shots.find((it) => it.key === key)
    if (!shot) return
    this.drop(shot)
    this.set({ problem: undefined })
    // One that is still on its way is removed when it arrives.
    if (shot.name) this.removals.add(shot.name)
    this.schedule(0)
  }

  /** Sends the message. It keeps everything when that fails. */
  async send(): Promise<void> {
    if (this.view.sending || !this.view.ready || isEmpty(this.view)) return
    this.set({ sending: true, problem: undefined })
    try {
      await Promise.all(this.uploads.values())
      // An image was refused: the user decides whether to send without it.
      if (this.view.problem) return
      if (this.view.shots.some((shot) => !shot.name)) throw new NetworkError("Can't reach the server.")
      await this.syncing?.catch(() => undefined)
      // The answer to this save names the draft, and holds this form's text, whoever wrote to it last.
      this.dirty = true
      const earlier = this.unconfirmed
      const draft = await this.sync()
      // An earlier try that had no answer did arrive. What was written since stays a draft.
      if (earlier && this.sent === earlier.draft) return
      if (!draft) throw new Error('the server has no draft')
      const text = this.view.text
      this.unconfirmed = { draft, text }
      const ticket = await sendDraft(this.slot, draft)
      this.unconfirmed = undefined
      this.finish(ticket, draft, text)
    } catch (error) {
      // A refusal is an answer: nothing was sent.
      if (!passes(error)) this.unconfirmed = undefined
      this.set({ problem: why(error, 'Not sent') })
    } finally {
      this.set({ sending: false })
      this.retryNow()
    }
  }

  /** The form or the page goes away: saves what is not saved, with a request that outlives the page. */
  leave() {
    // While it is being sent moss has the text, and a save now would start a second draft.
    if (!this.dirty || !this.loaded || this.view.sending || this.unconfirmed) return
    const editedAt = this.editedAt
    // Asked more than once: the page says that it is hidden and that it goes, and the button and the form both hear it.
    if (this.leftAt === editedAt) return
    this.leftAt = editedAt
    window.clearTimeout(this.timer)
    saveDraft(this.slot, this.body(), true).then(() => this.saved(editedAt), () => {
      this.leftAt = undefined
      this.schedule(RETRY_MS)
    })
  }

  /** Tries again now whatever waits for the server. */
  retryNow() {
    if (!this.loaded || this.dirty || this.unconfirmed || this.removals.size > 0) this.schedule(0)
  }

  /** The person signed out: no more requests. The text stays in this browser for when they are back. */
  stop() {
    this.stopped = true
    window.clearTimeout(this.timer)
  }

  // --- the parts ---

  private set(change: Partial<DraftView>) {
    const next = { ...this.view, ...change }
    next.save = this.saveState(next)
    next.page = this.context.page
    this.view = next
    this.watchers.forEach((fn) => fn())
  }

  private failed: 'retrying' | 'refused' | undefined
  private saveState(view: DraftView): SaveState {
    const { ready, shots } = view
    if (!ready) return this.dirty ? 'saving' : 'idle'
    if (this.failed) return this.failed
    if (shots.some((shot) => shot.waiting)) return 'retrying'
    if (this.dirty || this.removals.size > 0 || shots.some((shot) => !shot.name)) return 'saving'
    return isEmpty(view) ? 'idle' : 'saved'
  }

  private body() {
    const context = { ...this.context, version: this.context.version || this.version }
    return { text: this.view.text, context, editor: this.editor, edited_at: this.editedAt }
  }

  private keepHere() {
    writeStored(this.mirror, isEmpty(this.view) && !this.dirty ? null : { text: this.view.text, context: this.context, editedAt: this.editedAt, saved: !this.dirty })
  }

  /** The draft changed here: keeps it in this browser now and on moss soon. */
  private touch() {
    this.editedAt = Math.max(Date.now(), this.editedAt + 1)
    this.dirty = true
    this.failed = undefined
    this.keepHere()
    this.set({})
    this.schedule(SAVE_AFTER_MS)
  }

  private saved(editedAt: number) {
    if (this.editedAt !== editedAt) return
    this.dirty = false
    this.keepHere()
    this.set({})
  }

  private schedule(ms: number) {
    if (this.stopped) return
    window.clearTimeout(this.timer)
    this.timer = window.setTimeout(() => { if (!this.view.sending) this.sync().catch(() => undefined) }, ms)
  }

  private lastDraft: string | undefined
  /** The draft that moss last made a ticket or a message of. */
  private sent: string | undefined
  /** Brings moss up to date, one request at a time. Answers the draft's id; throws when moss was not reached or said no. */
  private async sync(): Promise<string | undefined> {
    if (this.syncing) await this.syncing
    else {
      window.clearTimeout(this.timer)
      this.syncing = this.bringUpToDate()
      try {
        await this.syncing
        this.failed = undefined
        // Keys pressed during the save.
        if (this.dirty || this.removals.size > 0) this.schedule(SAVE_AFTER_MS)
      } catch (error) {
        const again = passes(error)
        this.failed = again ? 'retrying' : 'refused'
        if (again) this.schedule(RETRY_MS)
        else if (!this.view.sending) this.set({ problem: why(error, 'Not saved') })
        throw error
      } finally {
        this.syncing = undefined
        this.set({})
      }
    }
    return this.lastDraft
  }

  private async bringUpToDate() {
    if (!this.loaded) await this.load()
    if (this.unconfirmed) {
      const { draft, text } = this.unconfirmed
      const ticket = await findSent(this.slot, draft)
      this.unconfirmed = undefined
      if (ticket) this.finish(ticket, draft, text)
    }
    for (const name of this.removals) {
      await removeDraftImage(this.slot, name).catch((error: unknown) => {
        if (!(error instanceof ApiError && error.status === 404)) throw error
      })
      this.removals.delete(name)
    }
    if (this.dirty) {
      const editedAt = this.editedAt
      const draft = await saveDraft(this.slot, this.body())
      this.lastDraft = draft?.id
      this.saved(editedAt)
    }
  }

  /** Shows the text that this browser holds. */
  private take(it: Mirror) {
    this.context = it.context
    this.editedAt = it.editedAt
    this.dirty = !it.saved
    this.set({ text: it.text })
  }

  private async load() {
    try {
      const draft = await readDraft(this.slot)
      this.loaded = true
      const { base } = this
      const typed = this.editedAt !== base.editedAt
      const elsewhere = draft && draft.text !== '' && draft.text !== base.text && (base.saved || draft.edited_at > base.editedAt)
      // Read after the answer: the form takes text while it waits.
      const here = readStored(this.mirror)
      if (typed && elsewhere) {
        // Another device saved its own text, which this form did not show yet. Both stay.
        this.context = draft.context
        this.set({ text: `${draft.text}\n${this.view.text}` })
        this.touch()
      } else if (here && !here.saved && here.editedAt >= (draft?.edited_at ?? 0)) this.take(here)
      else {
        this.context = draft?.context ?? this.context
        this.editedAt = draft?.edited_at ?? 0
        this.dirty = false
        this.set({ text: draft?.text ?? '' })
      }
      const mine = new Set(this.view.shots.map((shot) => shot.name))
      const held = new Set(draft?.images)
      this.set({
        ready: true,
        shots: [
          ...(draft?.images ?? []).filter((name) => !mine.has(name) && !this.removals.has(name))
            .map((name) => ({ key: name, name, url: draftImageUrl(this.slot, name) })),
          ...this.view.shots.filter((shot) => !shot.name || held.has(shot.name)),
        ],
      })
      this.keepHere()
    } catch (error) {
      // moss cannot be reached: the form opens with what this browser holds.
      if (!this.view.ready) {
        const here = readStored(this.mirror)
        if (here) this.take(here)
        this.set({ ready: true })
      }
      throw error
    } finally {
      const files = this.early
      this.early = []
      if (files.length > 0) this.addFiles(files)
    }
  }

  private upload(key: string, file: File) {
    const find = () => this.view.shots.find((shot) => shot.key === key)
    const change = (to: Partial<Shot>) => this.set({ shots: this.view.shots.map((shot) => (shot.key === key ? { ...shot, ...to } : shot)) })
    const attempt = uploadDraftImage(this.slot, file, (progress) => change({ progress })).then(
      (name) => {
        this.uploads.delete(key)
        if (!find()) {
          this.removals.add(name)
          this.schedule(0)
          return
        }
        change({ name, progress: undefined, waiting: undefined })
        // The save after it gives a draft that is only an image its place.
        this.touch()
      },
      (error: unknown) => {
        this.uploads.delete(key)
        const shot = find()
        if (!shot) return
        if (!passes(error)) {
          this.drop(shot)
          this.set({ problem: why(error, "Couldn't add the image") })
          return
        }
        change({ progress: undefined, waiting: true })
        let timer = 0
        const again = () => {
          window.clearTimeout(timer)
          window.removeEventListener('online', again)
          if (!find() || this.stopped) return
          change({ waiting: undefined, progress: 0 })
          this.upload(key, file)
        }
        timer = window.setTimeout(again, RETRY_MS)
        window.addEventListener('online', again)
      },
    )
    this.uploads.set(key, attempt)
  }

  private drop(shot: Shot) {
    if (shot.url.startsWith('blob:')) URL.revokeObjectURL(shot.url)
    this.set({ shots: this.view.shots.filter((it) => it.key !== shot.key) })
  }

  /** moss has made a ticket or a message of `text` and of every image. What was written since stays, as a new draft. */
  private finish(ticket: BugTicket, draft: string, text: string) {
    this.sent = draft
    for (const shot of this.view.shots) if (shot.name) this.drop(shot)
    if (this.view.text === text) {
      this.dirty = false
      this.context = NO_CONTEXT
      this.set({ text: '', problem: undefined })
      this.keepHere()
    } else this.touch()
    this.sentWatchers.forEach((fn) => fn(ticket))
  }
}

export const isEmpty = ({ text, shots }: Pick<DraftView, 'text' | 'shots'>) => text.trim() === '' && shots.length === 0

const keepers = new Map<string, DraftKeeper>()
onSessionEnd(() => {
  keepers.forEach((keeper) => keeper.stop())
  keepers.clear()
})

/** The one keeper of a user's draft. It outlives the form, so an upload goes on while the form is closed. */
export function draftKeeper(userId: string, slot = NEW_REPORT): DraftKeeper {
  const id = `${userId}.${slot}`
  let keeper = keepers.get(id)
  if (!keeper) keepers.set(id, (keeper = new DraftKeeper(userId, slot)))
  return keeper
}

export const useDraft = (keeper: DraftKeeper): DraftView => useSyncExternalStore(keeper.watch, keeper.read)

/** Keeps the draft up to date while a form or the button shows it: gets it now, and saves it when the page goes away. */
export function useOpenDraft(keeper: DraftKeeper) {
  useEffect(() => {
    const leave = () => keeper.leave()
    const onVisible = () => { if (document.visibilityState === 'hidden') keeper.leave(); else keeper.retryNow() }
    const online = () => keeper.retryNow()
    keeper.open()
    window.addEventListener('pagehide', leave)
    window.addEventListener('online', online)
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.removeEventListener('pagehide', leave)
      window.removeEventListener('online', online)
      document.removeEventListener('visibilitychange', onVisible)
      keeper.leave()
    }
  }, [keeper])
}
