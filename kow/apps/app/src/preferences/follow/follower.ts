import { ApiError, readStored, subscribeStored, writeStored } from '@kow/shared'
import { PREFS_OWNER, prefsSeededKey } from '../../storageKeys'
import { reportFailedSave, saveStarted } from './failedSaves'
import type { FollowedDoc, StoredDoc } from './followDoc'

/** Makes the settings of `FOLLOWED` follow the user. localStorage is the first answer and the cache: kow reads it first and
    never waits for moss. This class reads each document from moss (at sign-in, on a `preference` change of the event
    stream, and on a `reset`), writes what moss holds into localStorage, and writes a setting that changed on this device to
    moss. moss wins a conflict. */
export class PreferenceFollower {
  /** Every pull and every write of one key waits for the one before it, so a write reads the document that the pull before it saved. */
  private readonly queues = new Map<string, Promise<unknown>>()
  /** The fields of each document as this device held them at the last look, as JSON by field name. */
  private readonly seen = new Map<string, Map<string, string>>()
  /** Fields changed on this device whose save has not begun. Every answer of moss is older than them, so a pull does not replace them. */
  private readonly unsaved = new Map<string, Set<string>>()
  /** Fields that another tab changed, which that tab saves. A read that is on its way can be older, so it does not replace them. */
  private readonly elsewhere = new Map<string, Set<string>>()
  private readonly lastPull = new Map<string, number>()
  private counter = 0
  private connectedAt = 0
  private applying = false
  private stopped = false
  private unsubscribe: (() => void)[] = []
  /** Which keys this browser has already moved to moss for this user: not repeated after a key is cleared elsewhere. */
  private readonly seededKey
  /** Documents whose local keys were put back to the defaults for this user: what they hold now is nobody's choice, so it is not uploaded. A change made here ends that. */
  private readonly forgotten = new Set<string>()
  /** Of an exact document: what moss held at the last answer. */
  private readonly confirmed = new Map<string, StoredDoc>()

  constructor(private readonly docs: readonly FollowedDoc[], private readonly userId: string, private readonly log: (message: string, error: unknown) => void = (message, error) => console.warn(message, error)) {
    this.seededKey = prefsSeededKey(userId)
  }

  /** Starts to watch the local keys. A change of one is written to moss. */
  start(): void {
    // The local keys are not per user. When they hold the settings of someone else, they go back to the defaults before
    // anything is read or sent: moss's values for this user then replace them, and none of them is uploaded as this user's.
    const owner = readStored(PREFS_OWNER)
    if (owner !== null && owner !== this.userId) {
      for (const doc of this.docs) { doc.forget(); this.forgotten.add(doc.key) }
    }
    this.claim()
    for (const doc of this.docs) {
      this.seen.set(doc.key, snapshot(doc))
      for (const local of doc.locals) this.unsubscribe.push(subscribeStored(local, (elsewhere) => (elsewhere ? this.changedElsewhere(doc) : this.localChanged(doc))))
    }
  }

  stop(): void {
    this.stopped = true
    this.unsubscribe.forEach((fn) => fn())
    this.unsubscribe = []
  }

  /** The event socket is about to open. Its `reset {connected}` covers the documents pulled before now. */
  connecting(): void {
    this.connectedAt = this.counter
  }

  /** `reset`: after `connected`, the documents pulled since `connecting` are not read again; after `overflow` all are. */
  reset(reason: 'connected' | 'overflow'): void {
    for (const doc of this.docs) {
      if (reason === 'connected' && (this.lastPull.get(doc.key) ?? 0) > this.connectedAt) continue
      this.pullNewer(doc)
    }
  }

  /** `change` of kind `preference`: the keys in `ids`. A key that kow does not follow is not read. */
  changed(ids: readonly string[]): void {
    for (const doc of this.docs) if (ids.includes(doc.key)) this.pullNewer(doc)
  }

  /** Reads every followed document. */
  pullAll(): void {
    for (const doc of this.docs) this.pull(doc)
  }

  /** moss has something newer than what the other tabs wrote so far, so the read that starts now may replace that. */
  private pullNewer(doc: FollowedDoc): void {
    this.elsewhere.delete(doc.key)
    this.pull(doc)
  }

  private pull(doc: FollowedDoc): void {
    this.enqueue(doc.key, async () => {
      this.lastPull.set(doc.key, ++this.counter)
      let theirs: ReadonlySet<string> = new Set()
      let stored: StoredDoc | undefined
      try {
        stored = await doc.pull(
          () => { theirs = this.unheard(doc); this.applying = true; return new Set([...this.unsavedOf(doc), ...(this.elsewhere.get(doc.key) ?? []), ...theirs]) },
          () => { this.applying = false },
        )
      } catch (error) {
        this.log(`kownip could not read the preference ${doc.key}; it keeps the value of this device`, error)
        // The screens that wait for this document go on with what this device has, or the defaults.
        if (doc.exact) this.write(() => doc.apply({ ...this.confirmed.get(doc.key), ...doc.read() }, new Set()))
        return
      }
      if (doc.exact) this.confirmed.set(doc.key, stored ?? {})
      this.look(doc, theirs)
      await this.seed(doc, stored)
    })
  }

  /** The first time this browser meets a key, the local fields that moss does not have go to moss (all of them when moss has no
      document). What moss holds wins. Once only per browser and user, and never values of another user (those are forgotten). */
  private async seed(doc: FollowedDoc, stored: StoredDoc | undefined): Promise<void> {
    if (readStored(this.seededKey).includes(doc.key)) return
    if (this.forgotten.has(doc.key)) {
      // What this browser holds is nobody's choice, so nothing goes up; a document that moss has needs no further look.
      if (stored !== undefined) this.markSeeded(doc.key)
      return
    }
    try {
      await doc.upload(stored)
    } catch (error) {
      this.log(`kownip could not save the preference ${doc.key} to the server; it keeps the value of this device`, error)
      return
    }
    this.markSeeded(doc.key)
  }

  private unsavedOf(doc: FollowedDoc): Set<string> {
    let names = this.unsaved.get(doc.key)
    if (!names) this.unsaved.set(doc.key, (names = new Set()))
    return names
  }

  /** The fields that another tab wrote a moment ago: its storage event is still on the way. */
  private unheard(doc: FollowedDoc): Set<string> {
    return changes(this.seen.get(doc.key), snapshot(doc))
  }

  /** What the local keys hold now is known, except the fields in `unheard`: their event must still count as a change. */
  private look(doc: FollowedDoc, unheard: ReadonlySet<string> = new Set()): void {
    const now = snapshot(doc)
    const before = this.seen.get(doc.key)
    for (const name of unheard) {
      const was = before?.get(name)
      if (was === undefined) now.delete(name)
      else now.set(name, was)
    }
    this.seen.set(doc.key, now)
  }

  /** Writes into the local keys what moss has, not a choice of the person. */
  private write(apply: () => void): void {
    this.applying = true
    try { apply() } finally { this.applying = false }
  }

  /** The followed local keys hold this user's settings from now on. */
  private claim(): void {
    if (readStored(PREFS_OWNER) !== this.userId) writeStored(PREFS_OWNER, this.userId)
  }

  private markSeeded(key: string): void {
    const known = readStored(this.seededKey)
    if (!known.includes(key)) writeStored(this.seededKey, [...known, key])
  }

  /** Another tab of this browser wrote a local key: a choice made there, or what it read from moss. It saves the choice itself, and
      takes it back when the save fails. */
  private changedElsewhere(doc: FollowedDoc): void {
    if (this.stopped) return
    const now = snapshot(doc)
    const names = changes(this.seen.get(doc.key), now)
    this.seen.set(doc.key, now)
    if (names.size === 0) return
    this.elsewhere.set(doc.key, new Set([...(this.elsewhere.get(doc.key) ?? []), ...names]))
    if (doc.exact) saveStarted(doc.key)
  }

  private localChanged(doc: FollowedDoc): void {
    if (this.applying || this.stopped) return
    this.claim()
    this.forgotten.delete(doc.key)
    const now = snapshot(doc)
    const names = changes(this.seen.get(doc.key), now)
    this.seen.set(doc.key, now)
    if (names.size === 0) return
    const unsaved = this.unsavedOf(doc)
    names.forEach((name) => unsaved.add(name))
    if (doc.exact) return this.saveExact(doc, unsaved)
    this.enqueue(doc.key, async () => {
      names.forEach((name) => unsaved.delete(name))
      try {
        await doc.patch(names)
      } catch (error) {
        // A refusal (400 `invalid_preference`) is a bug of this client, and a lost connection is not the person's concern: the value stays on this device.
        const refused = error instanceof ApiError && error.status === 400
        this.log(refused ? `the server refused the preference ${doc.key}; kownip keeps the value of this device` : `kownip could not save the preference ${doc.key} to the server; it keeps the value of this device`, error)
      }
    })
  }

  /** Saves what is not saved yet. Fast changes share one save, which sends the newest values. After a save that fails with
      nothing newer to send, the local keys go back to what moss has, and the setting says that the save failed. */
  private saveExact(doc: FollowedDoc, unsaved: Set<string>): void {
    saveStarted(doc.key)
    this.enqueue(doc.key, async () => {
      if (unsaved.size === 0) return
      const sending = new Set(unsaved)
      unsaved.clear()
      try {
        this.confirmed.set(doc.key, await doc.patch(sending))
      } catch (error) {
        this.log(`kownip could not save the preference ${doc.key} to the server`, error)
        // A newer change is waiting: its save sends these fields too.
        if (unsaved.size > 0) { sending.forEach((name) => unsaved.add(name)); return }
        const keep = new Set(Object.keys(doc.read()).filter((name) => !sending.has(name)))
        const theirs = this.unheard(doc)
        this.write(() => doc.apply(this.confirmed.get(doc.key) ?? {}, new Set([...keep, ...theirs])))
        this.look(doc, theirs)
        reportFailedSave(doc.key, sending)
      }
    })
  }

  private enqueue(key: string, job: () => Promise<void>): void {
    const run = (this.queues.get(key) ?? Promise.resolve()).then(() => (this.stopped ? undefined : oneTabAtATime(key, job)))
    this.queues.set(key, run)
    void run.finally(() => { if (this.queues.get(key) === run) this.queues.delete(key) })
  }

  /** Resolves when the work queued so far has ended. For tests. */
  idle(): Promise<unknown> {
    return Promise.all([...this.queues.values()])
  }
}

/** How long a tab waits for another one that reads or saves the same document (ms). */
const TAB_WAIT_MS = 10_000

/** Runs `job` while no other tab reads or saves the document `key`: a save reads the document, changes it and writes it, and
    two tabs that do this at once would undo each other. Goes on without the lock where the browser has none (a page that is
    not on HTTPS or localhost), and when another tab holds it too long. */
async function oneTabAtATime(key: string, job: () => Promise<void>): Promise<void> {
  if (!('locks' in navigator)) return job()
  let started = false
  try {
    await navigator.locks.request(`kow.prefs.${key}`, { signal: AbortSignal.timeout(TAB_WAIT_MS) }, () => { started = true; return job() })
  } catch (error) {
    if (started) throw error
    await job()
  }
}

/** The fields whose value is not the one last seen. */
const changes = (seen: ReadonlyMap<string, string> | undefined, now: ReadonlyMap<string, string>): Set<string> =>
  new Set([...now.keys()].filter((name) => now.get(name) !== seen?.get(name)))

const snapshot = (doc: FollowedDoc): Map<string, string> =>
  new Map(Object.entries(doc.read()).map(([name, value]) => [name, JSON.stringify(value)]))
