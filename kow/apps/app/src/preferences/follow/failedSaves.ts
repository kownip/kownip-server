import { useSyncExternalStore } from 'react'

/* The fields of the exact documents (`followDoc.ts`) whose last save failed. The setting took the change back, and says so
   until the person changes a setting of the document again. For this visit only. */

const failed = new Set<string>()
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((fn) => fn())
const name = (doc: string, field: string) => `${doc}.${field}`

export function reportFailedSave(doc: string, fields: Iterable<string>): void {
  for (const field of fields) failed.add(name(doc, field))
  changed()
}

/** The person changed a setting of the document: what failed before is of no interest. */
export function saveStarted(doc: string): void {
  for (const one of [...failed]) if (one.startsWith(name(doc, ''))) failed.delete(one)
  changed()
}

const subscribe = (fn: () => void) => {
  listeners.add(fn)
  return () => { listeners.delete(fn) }
}

/** Whether the last save of one of these fields failed; without `fields`, of any field of the document. */
export const useSaveFailed = (doc: string, fields?: readonly string[]) =>
  useSyncExternalStore(subscribe, () => [...failed].some((one) => (fields ? fields.some((field) => one === name(doc, field)) : one.startsWith(name(doc, '')))))
