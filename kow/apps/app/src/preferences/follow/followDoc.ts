import type { StoredKey } from '@kow/shared'
import { clearStored, readRaw, readStored, writeStored } from '@kow/shared'
import { loadFollowedPreference, savePreference, type PreferenceDoc } from '../../queries/preferences'

/* A preference document of moss that follows the user: which localStorage keys it covers, how to read their values as the
   fields of the document, and how to write the fields of a document back. localStorage stays the first answer and the cache. */

/** The fields of a document, without its `version`. */
export type Fields<D> = Partial<Omit<D, 'version'>>

/** One setting (or a few that share one local key) of a document. */
export interface Part<D> {
  /** The local keys it reads and writes. */
  readonly locals: readonly { readonly key: string }[]
  /** The fields that this device holds a value for. A key never written here gives no field. */
  read(): Fields<D>
  /** Writes the fields of `doc` into the local keys, except the fields in `skip`. A field that moss lacks, or that does not fit, changes nothing. */
  apply(doc: D, skip: ReadonlySet<string>): void
  /** Puts the local keys back to their defaults (what another person left on this browser is not this person's). */
  forget(): void
}

/** A followed document, with its type closed over: the follower handles all of them alike. */
export interface FollowedDoc {
  readonly key: string
  readonly locals: readonly { readonly key: string }[]
  /** The fields that this device holds, by field name. */
  read(): Record<string, unknown>
  /** Puts the local keys of this document back to their defaults, so the screens show the defaults until moss answers. */
  forget(): void
  /** The local keys say what moss has and nothing else: a field that moss lacks goes back to its default, and a save that
      fails is taken back and reported (`failedSaves.ts`). Without it a failed save stays on this device. */
  readonly exact: boolean
  /** Writes the fields that `stored` holds into the local keys, except the ones in `skip`. */
  apply(stored: StoredDoc, skip: ReadonlySet<string>): void
  /** Reads the stored document and writes what it holds into the local keys. `begin` is called once the answer is here,
      just before the writes, and gives the fields to leave alone; `end` is called after them. Gives the stored document, or
      `undefined` when moss has none for the key (404 `no_preference`). */
  pull(begin: () => ReadonlySet<string>, end: () => void): Promise<StoredDoc | undefined>
  /** Saves the fields in `names` (read now) into the stored document. The fields of other settings in it stay. Gives the
      document as saved. */
  patch(names: ReadonlySet<string>): Promise<StoredDoc>
  /** Saves the fields this device holds and `stored` lacks (all of them when moss has no document yet). `stored` is what the
      pull just before gave, so the document is not read twice. A field moss already holds is never changed. False when
      there was nothing to add. */
  upload(stored: StoredDoc | undefined): Promise<boolean>
}

/** A stored document as the follower sees it: it only hands it from `pull` to `upload`. */
export type StoredDoc = Readonly<Record<string, unknown>>

/** `upgrade` writes what an older kownip stored in the way that moss takes now. A save sends the whole document, so without it moss
    would refuse a change of another field. */
export function followDoc<D extends PreferenceDoc>(key: string, empty: D, parts: readonly Part<D>[], { exact = false, upgrade = (doc) => doc }: { exact?: boolean; upgrade?: (doc: D) => D } = {}): FollowedDoc {
  const load = async () => {
    const doc = await loadFollowedPreference<D>(key)
    return doc && upgrade(doc)
  }
  const read = (): Fields<D> => Object.assign({}, ...parts.map((part) => part.read()))
  return {
    key,
    locals: parts.flatMap((part) => part.locals),
    read,
    forget: () => parts.forEach((part) => part.forget()),
    exact,
    // What is stored came from `pull` or `patch` of this document, so it is a D.
    apply: (stored, skip) => parts.forEach((part) => part.apply(stored as unknown as D, skip)),
    pull: async (begin, end) => {
      const doc = await load()
      if (doc === undefined && !exact) return undefined
      const skipped = begin()
      try {
        for (const part of parts) part.apply(doc ?? empty, skipped)
      } finally {
        end()
      }
      return doc
    },
    patch: async (names) => {
      const mine = read()
      // The names come from `read`, so they are fields of D; TypeScript cannot follow a name through `Object.fromEntries`.
      const changed = Object.fromEntries(Object.entries(mine).filter(([name]) => names.has(name))) as Fields<D>
      const current = (await load()) ?? empty
      const next = { ...current, ...changed, version: 1 as const }
      await savePreference(key, next)
      return next
    },
    upload: async (stored) => {
      const held = stored ?? {}
      const missing = Object.entries(read()).filter(([name]) => held[name] === undefined)
      if (missing.length === 0) return false
      await savePreference(key, { ...empty, ...held, ...Object.fromEntries(missing), version: 1 })
      return true
    },
  }
}

/** Whether a local key holds a value on this device (a key that was never written reads as its default, and is not sent). */
export const isStored = (k: { readonly key: string }) => readRaw(k.key) !== null

/** One local key for one field of the document. `toDoc` gives the field (or `undefined` when the value has no field to send),
    `fromDoc` checks what moss holds (`undefined`: it does not fit). */
export function scalar<D, L, F extends keyof Fields<D> & string>(
  field: F,
  local: StoredKey<L>,
  toDoc: (value: L) => Fields<D>[F] | undefined,
  fromDoc: (stored: unknown) => L | undefined,
  after?: (value: L) => void,
): Part<D> {
  return {
    locals: [local],
    read: () => {
      if (!isStored(local)) return {}
      const value = toDoc(readStored(local))
      return value === undefined ? {} : ({ [field]: value } as Fields<D>)
    },
    apply: (doc, skip) => {
      if (skip.has(field)) return
      const next = fromDoc((doc as Record<string, unknown>)[field])
      if (next === undefined || JSON.stringify(next) === JSON.stringify(readStored(local))) return
      writeStored(local, next)
      after?.(next)
    },
    forget: () => {
      if (!isStored(local)) return
      clearStored(local)
      after?.(local.initial)
    },
  }
}
