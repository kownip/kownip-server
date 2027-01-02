import { defineKey } from '@kow/shared'
import { isRowKey, type RowKey, type ShownRows } from './home/rowOrder'

/** The viewer's localStorage keys, as they have always been written (a saved setting survives only if its key string
    and its shape stay as they are). The shared package's keys are in `@kow/shared` (`STORAGE_KEYS`), the portal's in
    `admin/storageKeys.ts`. */

/** Library ids pinned to Browse. */
export const PINS = defineKey<string[]>('kow.pins', [], (raw) =>
  Array.isArray(raw) ? raw.filter((id): id is string => typeof id === 'string') : undefined)

/** How the search results show: a list or cards. null is no choice yet: a tablet then has the cards, a wider window the list. */
export const SEARCH_VIEW = defineKey<'list' | 'cards' | null>('kow.search.view', null, (raw) => (raw === 'list' || raw === 'cards' ? raw : undefined))

const onOff = (raw: unknown) => (typeof raw === 'boolean' ? raw : undefined)

/** The calendar's settings, as this browser last knew them. moss holds them for the user (`preferences/follow/docs.ts`), and
    this copy is what the first frame shows, so a person who turned the calendar off never sees its button appear. */
export const CALENDAR_ENABLED = defineKey<boolean>('kow.calendar.enabled', true, onOff)
export const CALENDAR_VIEW = defineKey<'month' | 'week' | 'list'>('kow.calendar.view', 'month', (raw) => (raw === 'month' || raw === 'week' || raw === 'list' ? raw : undefined))
export const CALENDAR_WEEK_START = defineKey<'auto' | 'sunday' | 'monday'>('kow.calendar.weekStart', 'auto', (raw) => (raw === 'auto' || raw === 'sunday' || raw === 'monday' ? raw : undefined))
export const CALENDAR_SPECIALS = defineKey<boolean>('kow.calendar.specials', false, onOff)

/** Whether the server had acquisition when this browser last asked it. The first frame of the side rail goes by it, so My
    requests is there from the start and does not push the items below it down. */
export const ACQUISITION_SEEN = defineKey<boolean>('kow.acquisition.seen', false, onOff)

/** What Home shows, and the order of its rows. A field that is left out has its default. */
export interface HomeLayout {
  heroBanner?: boolean
  /** The person's own order. Empty is the default order. */
  customOrder?: RowKey[]
  /** The rows that the person turned on or off. */
  shownRows?: ShownRows
}

/** The parts of a stored Home layout that fit; one that does not fit is left out. */
export function parseHomeLayout(raw: unknown): HomeLayout | undefined {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return undefined
  const { heroBanner, customOrder, shownRows } = raw as Record<string, unknown>
  return {
    ...(typeof heroBanner === 'boolean' && { heroBanner }),
    ...(Array.isArray(customOrder) && { customOrder: customOrder.filter(isRowKey) }),
    ...(typeof shownRows === 'object' && shownRows !== null && !Array.isArray(shownRows) && {
      shownRows: Object.fromEntries(Object.entries(shownRows).filter((entry): entry is [RowKey, boolean] => isRowKey(entry[0]) && typeof entry[1] === 'boolean')),
    }),
  }
}

/** Home's layout, as this browser last knew it. moss holds it for the user (`preferences/follow/docs.ts`). `null` until moss
    has answered once: Home then waits, so that it never shows a banner or a row that the person turned off. A new shape gets a new key
    for the same reason: what the old key says cannot be read as the new shape (`APP_KEYS.legacyHomeLayout`). */
export const HOME_LAYOUT = defineKey<HomeLayout | null>('kow.home.layout.v2', null, parseHomeLayout)

/** The width of the libraries page's server pane, in px. */
export const LIBRARIES_PANE = defineKey<number>('kow.libraries.pane', 240, (raw) => (typeof raw === 'number' && Number.isFinite(raw) ? raw : undefined))

/** The player's volume, 0 to 1, on this device. The player reads it when the `playback` preference's `remember_volume` is on. */
export const PLAYER_VOLUME = defineKey<number>('kow.player.volume', 1, (raw) =>
  (typeof raw === 'number' && raw >= 0 && raw <= 1 ? raw : undefined))

/** On a touch tablet, how wide the bottom bar is: as wide as its tabs, or the whole screen. On this device. */
export const BOTTOM_BAR = defineKey<'compact' | 'full'>('kow.bottomBar', 'compact', (raw) => (raw === 'compact' || raw === 'full' ? raw : undefined))

/** The pages a person can put in the phone's bottom bar, in the order they have until the person moves them. */
export const BAR_CHOICES = ['library', 'search', 'discover', 'calendar', 'watchParty'] as const
export type BarPage = (typeof BAR_CHOICES)[number]

/** The pages with a tab in the phone's bottom bar, between Home and More (phone/barPages.ts). On this device. */
export const BAR_PAGES = defineKey<BarPage[]>('kow.barPages', ['library', 'search', 'calendar'], (raw) => (Array.isArray(raw) ? BAR_CHOICES.filter((page) => raw.includes(page)) : undefined))

/** The person's own order of those pages, in the bar and on More. Empty is the order of BAR_CHOICES. On this device. */
export const BAR_ORDER = defineKey<BarPage[]>('kow.barOrder', [], (raw) => (Array.isArray(raw) ? [...new Set(raw)].filter((page): page is BarPage => BAR_CHOICES.includes(page)) : undefined))

/** Whether the player shows its debug info panel, on this device. */
export const PLAYER_DEBUG_INFO = defineKey<boolean>('kow.player.debugInfo', false, (raw) => (typeof raw === 'boolean' ? raw : undefined))

/** The keys whose check needs a type of their own module: each is defined there, from this string. A key with an id in it
    (a user, a kind of stream) is a prefix. */
export const APP_KEYS = {
  cardSize: 'kow-card-size',
  swipeActions: 'kow-swipe-actions',
  /** The glass of the player's controls. Device only. */
  playerGlass: 'kow.player.glass',
  slashTip: 'kow.tip.slash',
  keyboardTipSeenPrefix: 'kow.keyboardTip.seen.',
  /** Home's one saved copy of its rows, one key for each server and user. */
  homeCopyPrefix: 'kow.home.copy:',
  /** What Home saved before the copy was one document: one key for each server and user. Deleted once, when the copy is first written. */
  legacyHomeRowsPrefix: 'kow.home.rows.v1:',
  /** The layout of Home with one switch for Continue Watching and a choice of order. Deleted with the keys above, never read. */
  legacyHomeLayout: 'kow.home.layout',
  /** The moss keys that this browser has already moved to moss for a user (one key for each user id). Device only. */
  prefsSeededPrefix: 'kow.prefs.seeded.',
  /** The user id whose settings the followed local keys hold (the last person who signed in or changed one here). Device only. */
  prefsOwner: 'kow.prefs.owner',
  watchPartyPrefs: 'kownip.watchParty.prefs',
  watchPartyEnabledPrefix: 'kownip.watchParty.enabled.',
  /** The Watch Party rooms that the user left and that moss may still count them in. One key for each user id. */
  watchPartyLeavesPrefix: 'kownip.watchParty.leaves.',
  watchPartySeekPrefix: 'kownip.watchParty.seekMs.',
} as const

/** The user whose settings the followed local keys hold (`APP_KEYS.prefsOwner`). */
export const PREFS_OWNER = defineKey<string | null>(APP_KEYS.prefsOwner, null, (raw) => (typeof raw === 'string' ? raw : undefined))
export const prefsSeededKey = (userId: string) =>
  defineKey<string[]>(`${APP_KEYS.prefsSeededPrefix}${userId}`, [], (raw) => (Array.isArray(raw) ? raw.filter((k): k is string => typeof k === 'string') : undefined))
