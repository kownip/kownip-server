import { SCHEME, applyScheme, clearStored, normalizeLayers, normalizeOverrides, readStored, writeStored, RECENT_MAX, RECENT_SEARCHES, SUBTITLE_STYLE, type components } from '@kow/shared'
import { BADGE_SETTINGS, CORNERS, DEFAULT_BADGES, LOOKS, parseShow } from '../../badges/model'
import { CARD_SIZE } from '../../cardSize'
import { DASHBOARD, PREFS, SETTINGS_ADVANCED, isRefresh, parseDashboard } from '../../portalPrefs'
import { CALENDAR_ENABLED, CALENDAR_SPECIALS, CALENDAR_VIEW, CALENDAR_WEEK_START, HOME_LAYOUT, PINS, SEARCH_VIEW, parseHomeLayout, type HomeLayout } from '../../storageKeys'
import { SWIPES, SWIPE_ACTIONS, type SwipeSlot } from '../../title/swipeActions'
import { followDoc, isStored, scalar, type FollowedDoc, type Part } from './followDoc'

/* The settings that follow the user, by moss key. What stays on the device is not here (see docs/user-preferences.md of
   the kownip docs: the look, the rail, pane widths, the device layer of the subtitle style, tips, Watch Party state, Home
   copies, table widths). A field that moss holds and that is not named here (the keyboard flags of `appearance`, kept
   by `help/helpButton.ts`) stays in the document when a field is saved. */

type Schemas = components['schemas']

const text = (stored: unknown): string | undefined => (typeof stored === 'string' ? stored : undefined)

const appearance = followDoc<Schemas['AppearancePreference']>('appearance', { version: 1 }, [
  // `SCHEME.parse` also takes the names a scheme had before it was renamed.
  scalar('scheme', SCHEME, (id) => id, (stored) => { const v = text(stored); return v === undefined ? undefined : SCHEME.parse(v) }, applyScheme),
  scalar('cardSize', CARD_SIZE, (size) => size, (stored) => { const v = text(stored); return v === undefined ? undefined : CARD_SIZE.parse(v) }),
])

/** What moss accepts of a library id. */
const LIBRARY_ID = /^[A-Za-z0-9_-]{1,128}$/
const MAX_PINS = 100

const browse = followDoc<Schemas['BrowsePreference']>('browse', { version: 1 }, [
  scalar('pinnedLibraries', PINS, (ids) => ids.filter((id) => LIBRARY_ID.test(id)).slice(0, MAX_PINS),
    (stored) => (Array.isArray(stored) && stored.every((id): id is string => typeof id === 'string') ? stored : undefined)),
  scalar('searchView', SEARCH_VIEW, (view) => view, (stored) => (stored === 'list' || stored === 'cards' ? stored : undefined)),
])

const SLOT_FIELDS = { 'left-short': 'leftShort', 'left-long': 'leftLong', 'right-short': 'rightShort', 'right-long': 'rightLong' } as const satisfies Record<SwipeSlot, string>
const SLOTS = Object.keys(SLOT_FIELDS) as SwipeSlot[]

/** The four swipes are one local object with the slot names kow has always stored; moss names them in camel case. */
const swipes: Part<Schemas['SwipeActionsPreference']> = {
  locals: [SWIPES],
  read: () => {
    if (!isStored(SWIPES)) return {}
    const saved = readStored(SWIPES)
    return Object.fromEntries(SLOTS.map((slot) => [SLOT_FIELDS[slot], saved[slot]]))
  },
  apply: (doc, skip) => {
    const saved = readStored(SWIPES)
    const next = { ...saved }
    for (const slot of SLOTS) {
      const field = SLOT_FIELDS[slot]
      const action = doc[field]
      if (!skip.has(field) && action !== undefined && SWIPE_ACTIONS.includes(action)) next[slot] = action
    }
    if (SLOTS.some((slot) => next[slot] !== saved[slot])) writeStored(SWIPES, next)
  },
  forget: () => clearStored(SWIPES),
}
const swipeActions = followDoc<Schemas['SwipeActionsPreference']>('swipe-actions', { version: 1 }, [swipes])

const recentSearches = followDoc<Schemas['RecentSearchesPreference']>('recent-searches', { version: 1 }, [
  scalar('items', RECENT_SEARCHES,
    // moss refuses a blank search, one over 200 characters, and more than 20.
    (items) => items.filter((q) => q.trim() !== '' && q.length <= 200).slice(0, 20),
    (stored) => (Array.isArray(stored) ? stored.filter((q): q is string => typeof q === 'string').slice(0, RECENT_MAX) : undefined)),
])

/** moss holds the preset and the account layer. The device layer is this device's alone (moss refuses a `device` field)
    and stays as it is when the account layer changes. */
const subtitles: Part<Schemas['SubtitleStylePreference']> = {
  locals: [SUBTITLE_STYLE],
  read: () => {
    if (!isStored(SUBTITLE_STYLE)) return {}
    const { preset, account } = readStored(SUBTITLE_STYLE)
    return { preset, account }
  },
  apply: (doc, skip) => {
    const saved = readStored(SUBTITLE_STYLE)
    const preset = !skip.has('preset') && typeof doc.preset === 'string' && doc.preset.length >= 1 && doc.preset.length <= 64 ? doc.preset : saved.preset
    const account = !skip.has('account') && doc.account !== undefined ? normalizeOverrides(doc.account) : saved.account
    if (preset === saved.preset && JSON.stringify(account) === JSON.stringify(saved.account)) return
    writeStored(SUBTITLE_STYLE, normalizeLayers({ ...saved, preset, account }))
  },
  // The device layer is this device's alone, whoever signs in: only the account layer goes back to its default.
  forget: () => {
    if (!isStored(SUBTITLE_STYLE)) return
    const { preset, account } = SUBTITLE_STYLE.initial
    writeStored(SUBTITLE_STYLE, normalizeLayers({ ...readStored(SUBTITLE_STYLE), preset, account }))
  },
}
const subtitleStyle = followDoc<Schemas['SubtitleStylePreference']>('subtitle-style', { version: 1 }, [subtitles])

const adminPortal = followDoc<Schemas['AdminPortalPreference']>('admin-portal', { version: 1 }, [
  scalar('refreshSeconds', PREFS, (prefs) => prefs.refreshSeconds, (stored) => (isRefresh(stored) ? { refreshSeconds: stored } : undefined)),
  scalar('showAdvancedSettings', SETTINGS_ADVANCED, (on) => on, (stored) => (typeof stored === 'boolean' ? stored : undefined)),
  scalar('dashboard', DASHBOARD, (widgets) => widgets ?? undefined, parseDashboard),
])

const onOff = (stored: unknown) => (typeof stored === 'boolean' ? stored : undefined)

const calendar = followDoc<Schemas['CalendarPreference']>('calendar', { version: 1 }, [
  scalar('enabled', CALENDAR_ENABLED, (on) => on, onOff),
  scalar('view', CALENDAR_VIEW, (view) => view, CALENDAR_VIEW.parse),
  scalar('weekStart', CALENDAR_WEEK_START, (start) => start, CALENDAR_WEEK_START.parse),
  scalar('specials', CALENDAR_SPECIALS, (on) => on, onOff),
])

/** What Home shows and the order of its rows: one local key for all the fields, so a screen sees one change. It is written
    at the first answer of moss, also when moss has nothing: that says that the layout is known (`home/layout.ts`). */
const homeLayout: Part<Schemas['HomePreference']> = {
  locals: [HOME_LAYOUT],
  read: () => ({ ...readStored(HOME_LAYOUT) }),
  apply: (doc, skip) => {
    const saved = readStored(HOME_LAYOUT)
    const kept = Object.fromEntries(Object.entries(saved ?? {}).filter(([field]) => skip.has(field))) as HomeLayout
    const next = { ...parseHomeLayout(doc), ...kept }
    if (saved === null || JSON.stringify(next) !== JSON.stringify(saved)) writeStored(HOME_LAYOUT, next)
  },
  forget: () => clearStored(HOME_LAYOUT),
}
const home = followDoc<Schemas['HomePreference']>('home', { version: 1 }, [homeLayout], { exact: true })

/** The badges on posters are one local value; moss has a field for each part. */
const badgeParts: Part<Schemas['BadgesPreference']> = {
  locals: [BADGE_SETTINGS],
  read: () => {
    if (!isStored(BADGE_SETTINGS)) return {}
    const { enabled, show, corner, look } = readStored(BADGE_SETTINGS)
    return { enabled, show: [...show], corner, look }
  },
  apply: (doc, skip) => {
    const saved = readStored(BADGE_SETTINGS)
    const next = {
      enabled: skip.has('enabled') || typeof doc.enabled !== 'boolean' ? saved.enabled : doc.enabled,
      show: (!skip.has('show') && parseShow(doc.show)) || saved.show,
      corner: (!skip.has('corner') && CORNERS.find((corner) => corner === doc.corner)) || saved.corner,
      look: (!skip.has('look') && LOOKS.find((look) => look === doc.look)) || saved.look,
    }
    if (JSON.stringify(next) !== JSON.stringify({ ...DEFAULT_BADGES, ...saved })) writeStored(BADGE_SETTINGS, next)
  },
  forget: () => clearStored(BADGE_SETTINGS),
}
const badges = followDoc<Schemas['BadgesPreference']>('badges', { version: 1 }, [badgeParts])

/** Every document whose settings live in localStorage too. The documents that the client reads from moss on demand
    (`playback`, the language keys, the item and series keys) are not here, and the keyboard flags of `appearance` come
    through `help/helpButton.ts`. */
export const FOLLOWED: readonly FollowedDoc[] = [appearance, browse, swipeActions, recentSearches, subtitleStyle, adminPortal, calendar, home, badges]
