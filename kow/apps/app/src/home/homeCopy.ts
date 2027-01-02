import { defineKey, defineKeys, getConfig, readRaw, readStored, storedKeys, writeRaw, writeStored, clearStored } from '@kow/shared'
import { parseFacts } from '../badges/model'
import { APP_KEYS } from '../storageKeys'
import { MAX_ROW, type Title } from './model'
import type { DeferredRow } from './useHomeRows'

/** What the first screen of Home shows, saved so the next visit paints it before moss answers. It is always shown as
    old: every query it seeds loads again at once. Its Continue watching cards are only drawn: the positions change with
    every minute watched, so an old card must never be played from. One document for each server and user. */
export interface HomeCopy {
  v: 1
  at: number
  /** The first cards of each moss row, by row id. */
  fixed: Record<string, Title[]>
  /** The library and collection shelves, in the order Home draws them. */
  shelves: DeferredRow[]
  /** The first cards of the shelves that loaded, by `kind:id`. */
  deferred: Record<string, Title[]>
  /** The Continue watching cards, as the last visit ended: what they say is old, so Play asks moss before it plays. */
  continue?: Title[]
  /** What the hero shows for a title, by `kind:id`. */
  heroes: Record<string, SavedHero>
}

export interface SavedHero { backdrop?: string; logo?: string; tagline?: string; overview?: string }
type Now = Pick<HomeCopy, 'fixed' | 'shelves' | 'deferred'> & Partial<Pick<HomeCopy, 'continue' | 'heroes'>>

const MAX_AGE = 24 * 60 * 60 * 1000
/** A copy that did not change is written again after this long, so it does not age out while it is still right. */
const REFRESH_MS = 60 * 60 * 1000
export const MAX_SHELVES = 32
const MAX_BYTES = 256 * 1024
const MAX_CONTINUE = 10
const MAX_HEROES = 16
const MAX_OVERVIEW = 600

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const isTitle = (v: unknown): v is Title => isRecord(v) && typeof v.id === 'string' && typeof v.title === 'string' && (v.year === undefined || typeof v.year === 'number')
  && (v.kind === 'movie' || v.kind === 'series') && Array.isArray(v.genres) && v.genres.every((g) => typeof g === 'string') && typeof v.hue === 'number'
  && typeof v.meta === 'string' && (v.poster === undefined || typeof v.poster === 'string') && (v.playable === undefined || typeof v.playable === 'boolean')
  && (v.playId === undefined || typeof v.playId === 'string') && (v.resume === undefined || (isRecord(v.resume) && typeof v.resume.label === 'string' && typeof v.resume.pos === 'number' && typeof v.resume.at === 'number' && typeof v.resume.left === 'string'))
  && (v.badges === undefined || parseFacts(v.badges) !== undefined)
  && (v.hero === undefined || (isRecord(v.hero) && optional(v.hero.backdrop_url) && optional(v.hero.logo_url) && optional(v.hero.tagline) && optional(v.hero.overview)))
const isShelf = (v: unknown): v is DeferredRow => isRecord(v) && typeof v.id === 'string' && typeof v.name === 'string'
  && (v.kind === 'library' || v.kind === 'collection') && (v.to === undefined || typeof v.to === 'string')

/** The rows that are whole: a row with one bad card is left out, not repaired. */
const rows = (raw: unknown): Record<string, Title[]> => isRecord(raw)
  ? Object.fromEntries(Object.entries(raw).filter((entry): entry is [string, Title[]] => Array.isArray(entry[1]) && entry[1].every(isTitle)).slice(0, MAX_SHELVES).map(([id, items]) => [id, items.slice(0, MAX_ROW)]))
  : {}

const optional = (v: unknown) => v === undefined || typeof v === 'string'
const heroes = (raw: unknown): Record<string, SavedHero> => isRecord(raw)
  ? Object.fromEntries(Object.entries(raw).filter((entry): entry is [string, SavedHero] => isRecord(entry[1]) && ['backdrop', 'logo', 'tagline', 'overview'].every((k) => optional((entry[1] as Record<string, unknown>)[k]))).slice(0, MAX_HEROES))
  : {}
/** A Continue watching card must say which item it plays and how far it was; one that does not is not shown. */
const continueCards = (raw: unknown): Title[] | undefined => Array.isArray(raw) && raw.every((t) => isTitle(t) && t.playId !== undefined && t.resume !== undefined) ? (raw as Title[]).slice(0, MAX_CONTINUE) : undefined

function parse(raw: unknown): HomeCopy | undefined {
  if (!isRecord(raw) || raw.v !== 1 || typeof raw.at !== 'number' || !Array.isArray(raw.shelves)) return undefined
  return { v: 1, at: raw.at, fixed: rows(raw.fixed), shelves: raw.shelves.filter(isShelf).slice(0, MAX_SHELVES), deferred: rows(raw.deferred), continue: continueCards(raw.continue), heroes: heroes(raw.heroes) }
}

const homeCopyKey = defineKeys((scope: string) => defineKey<HomeCopy | null>(APP_KEYS.homeCopyPrefix + scope, null, parse))

/** Whose copy it is: the server and the user. Another user, or another server, has a key of its own. */
export const homeScope = (userId: string) => `${getConfig().apiBase || location.origin}:${userId}`

/** Removes the saved copies of every user of this server on this browser: the person who signs out may not be the only
    one who used it. Other servers' copies are not touched. */
export function forgetHomeCopies() {
  for (const key of storedKeys(APP_KEYS.homeCopyPrefix + homeScope(''))) clearStored({ key })
}

/** The saved copy, if there is a whole one that is not too old. */
export function readHomeCopy(scope: string): HomeCopy | undefined {
  const copy = readStored(homeCopyKey(scope))
  return copy && Date.now() - copy.at < MAX_AGE ? copy : undefined
}

let legacyDropped = false

/** Saves what Home shows now. The shelves of the copy are what Home has now, and the cards of the shelves that did not
    load this visit are gone: the copy only shrinks to the maximum size, by its last shelves. */
export function saveHomeCopy(scope: string, now: Now) {
  if (!legacyDropped) {
    legacyDropped = true
    for (const key of [...storedKeys(APP_KEYS.legacyHomeRowsPrefix), APP_KEYS.legacyHomeLayout]) clearStored({ key })
  }
  const next: HomeCopy = { v: 1, at: Date.now(), fixed: now.fixed, shelves: now.shelves.slice(0, MAX_SHELVES), deferred: { ...now.deferred }, continue: now.continue?.slice(0, MAX_CONTINUE), heroes: Object.fromEntries(Object.entries(now.heroes ?? {}).map(([id, hero]) => [id, { ...hero, overview: hero.overview?.slice(0, MAX_OVERVIEW) }])) }
  const tooBig = () => JSON.stringify(next).length * 2 > MAX_BYTES
  for (const part of [next.deferred, next.heroes]) {
    const ids = Object.keys(part)
    while (tooBig() && ids.length) delete part[ids.pop()!]
  }
  if (tooBig()) return
  const key = homeCopyKey(scope)
  const before = readStored(key)
  if (before && next.at - before.at < REFRESH_MS && JSON.stringify({ ...before, at: 0 }) === JSON.stringify({ ...next, at: 0 })) return
  writeStored(key, next)
}

/** Drops the title from every saved copy, for every server and user. Returns a function that puts the saved copies back
    as they were. */
export function dropCachedTitle(titleId: string): () => void {
  const before: Array<[string, string]> = []
  const without = (all: Record<string, Title[]>) => Object.fromEntries(Object.entries(all).map(([id, items]) => [id, items.filter((t) => t.id !== titleId)]))
  for (const key of storedKeys(APP_KEYS.homeCopyPrefix)) {
    const k = homeCopyKey(key.slice(APP_KEYS.homeCopyPrefix.length))
    const copy = readStored(k)
    if (!copy) continue
    const next = { ...copy, fixed: without(copy.fixed), deferred: without(copy.deferred), continue: copy.continue?.filter((t) => t.id !== titleId && t.playId !== titleId), heroes: Object.fromEntries(Object.entries(copy.heroes).filter(([id]) => !id.endsWith(`:${titleId}`))) }
    if (JSON.stringify(next) === JSON.stringify(copy)) continue
    before.push([key, readRaw(key)!])
    writeStored(k, next)
  }
  return () => {
    for (const [key, value] of before) writeRaw(key, value)
  }
}
