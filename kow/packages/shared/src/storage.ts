import { useCallback, useSyncExternalStore } from 'react'

/**
 * The one place that touches localStorage. A blocked or damaged store never throws: a read gives the key's
 * `initial`, and a write that fails still holds for this visit. A change in this tab, and one from another tab,
 * reach every reader.
 */
export interface StoredKey<T> {
  readonly key: string
  readonly initial: T
  /** Checks what was read (the parsed JSON, or the raw string for a text key). `undefined` means unusable: the key gets `initial`. */
  readonly parse: (raw: unknown) => T | undefined
  /** Set for a text key (a value that is not JSON, kept as the raw string it always was). */
  readonly text?: (value: T) => string
}

/** A key whose value is JSON. */
export function defineKey<T>(key: string, initial: T, parse: (raw: unknown) => T | undefined): StoredKey<T> {
  return { key, initial, parse }
}

/** A key whose value is a plain string, not JSON. `parse` gets that string; `text` makes it from a value. */
export function defineTextKey<T>(key: string, initial: T, parse: (raw: string) => T | undefined, text: (value: T) => string): StoredKey<T> {
  return { key, initial, parse: (raw) => parse(raw as string), text }
}

/** A key for each id (one per user, per kind): `family(id)` gives the same key object every time. */
export function defineKeys<T>(make: (id: string) => StoredKey<T>): (id: string) => StoredKey<T> {
  const made = new Map<string, StoredKey<T>>()
  return (id) => {
    let k = made.get(id)
    if (!k) made.set(id, (k = make(id)))
    return k
  }
}

// What a write that storage refused holds, so the choice lasts for this visit. `null` is a removal.
const unsaved = new Map<string, string | null>()
const listeners = new Map<string, Set<(elsewhere: boolean) => void>>()
const snapshots = new Map<string, { raw: string | null; value: unknown }>()

/** The raw string under `key`, or null when it is absent or storage is blocked. */
export function readRaw(key: string): string | null {
  if (unsaved.has(key)) return unsaved.get(key)!
  try { return localStorage.getItem(key) } catch { return null }
}

function notify(key: string | null, elsewhere: boolean) {
  if (key === null) for (const set of listeners.values()) set.forEach((fn) => fn(elsewhere))
  else listeners.get(key)?.forEach((fn) => fn(elsewhere))
}

/** Stores the raw string under `key` (null removes it). Never throws. */
export function writeRaw(key: string, raw: string | null): void {
  try {
    if (raw === null) localStorage.removeItem(key)
    else localStorage.setItem(key, raw)
    unsaved.delete(key)
  } catch {
    unsaved.set(key, raw)
  }
  notify(key, false)
}

/** Every stored key that starts with `prefix`. Empty when storage is blocked. */
export function storedKeys(prefix: string): string[] {
  try { return Object.keys(localStorage).filter((key) => key.startsWith(prefix)) } catch { return [] }
}

/** Drops what blocked storage refused. For tests: each starts as a new visit. */
export function forgetUnsaved(): void {
  unsaved.clear()
}

/** The value of `k`. The same object until the stored string changes, so it can be a React snapshot. */
export function readStored<T>(k: StoredKey<T>): T {
  const raw = readRaw(k.key)
  const known = snapshots.get(k.key)
  if (known && known.raw === raw) return known.value as T
  let value: T | undefined
  if (raw !== null) {
    try { value = k.parse(k.text ? raw : JSON.parse(raw)) } catch { /* damaged: the default */ }
  }
  const result = value === undefined ? k.initial : value
  snapshots.set(k.key, { raw, value: result })
  return result
}

export function writeStored<T>(k: StoredKey<T>, value: T): void {
  writeRaw(k.key, k.text ? k.text(value) : JSON.stringify(value))
}

/** Removes the stored value, so the key reads as its `initial`. */
export function clearStored(k: { readonly key: string }): void {
  writeRaw(k.key, null)
}

/** Calls `fn` when `k` changes. `elsewhere`: another tab wrote it. */
export function subscribeStored(k: { readonly key: string }, fn: (elsewhere: boolean) => void): () => void {
  let set = listeners.get(k.key)
  if (!set) listeners.set(k.key, (set = new Set()))
  set.add(fn)
  return () => {
    set.delete(fn)
    if (!set.size) listeners.delete(k.key)
  }
}

// Another tab wrote. What this tab could not save is old now.
function onStorage(event: StorageEvent) {
  if (event.key === null) unsaved.clear()
  else unsaved.delete(event.key)
  notify(event.key, true)
}
if (typeof window !== 'undefined') window.addEventListener('storage', onStorage)

/** A stored value and its setter (the setter takes a value or a function of the current one). */
export function useStored<T>(k: StoredKey<T>): [T, (next: T | ((previous: T) => T)) => void] {
  const value = useSyncExternalStore(
    useCallback((fn) => subscribeStored(k, fn), [k]),
    () => readStored(k),
    () => k.initial,
  )
  const set = useCallback((next: T | ((previous: T) => T)) => {
    writeStored(k, typeof next === 'function' ? (next as (previous: T) => T)(readStored(k)) : next)
  }, [k])
  return [value, set]
}
