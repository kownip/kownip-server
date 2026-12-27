import { defineTextKey, readRaw, readStored, writeStored } from './storage'
import { STORAGE_KEYS } from './storageKeys'

/** The colour schemes a person can choose from. Only these; the tokens for each are in tokens/schemes.css. */
export const SCHEMES = [
  { id: 'moss', label: 'Fern' },
  { id: 'ocean', label: 'Ocean' },
  { id: 'canyon', label: 'Canyon' },
  { id: 'nebula', label: 'Nebula' },
  { id: 'blossom', label: 'Blossom' },
] as const

export type SchemeId = (typeof SCHEMES)[number]['id']
export const DEFAULT_SCHEME: SchemeId = 'moss'

/** Ids a scheme went by before it was renamed, so a choice saved under one still applies. */
const RENAMED: Record<string, SchemeId> = { amber: 'canyon', violet: 'nebula', rose: 'blossom' }

const isScheme = (v: unknown): v is SchemeId => SCHEMES.some((s) => s.id === v)

/** The scheme id as plain text, as it has always been stored. */
export const SCHEME = defineTextKey<SchemeId>(STORAGE_KEYS.scheme, DEFAULT_SCHEME, (v) => (isScheme(v) ? v : Object.hasOwn(RENAMED, v) ? RENAMED[v] : undefined), (id) => id)

/** The scheme the person chose. needs moss: a per-user preference (`appearance`), kept in this browser for now. */
export const readScheme = (): SchemeId => readStored(SCHEME)

/** Puts the scheme on <html>, where the token blocks and the backdrop canvas pick it up. */
export function applyScheme(id: SchemeId) {
  document.documentElement.setAttribute('data-scheme', id)
}

/** Applies the saved scheme before the first render, so there is no flash of the default colours. */
export function installScheme() {
  const id = readScheme()
  applyScheme(id)
  // A scheme saved under a name it had before the rename is written again under its new name, so what is sent to moss and what is stored agree.
  if (readRaw(SCHEME.key) !== null && readRaw(SCHEME.key) !== id) writeStored(SCHEME, id)
}

export function saveScheme(id: SchemeId) {
  applyScheme(id)
  writeStored(SCHEME, id)
}
