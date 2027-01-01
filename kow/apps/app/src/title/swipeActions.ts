import { defineKey, readStored, useStored, writeStored } from '@kow/shared'
import { APP_KEYS } from '../storageKeys'

/** What a swipe across an episode row can do. */
export type SwipeAction = 'none' | 'play' | 'restart' | 'watched' | 'search'
/** A swipe's direction and reach. `left` moves the row to the left (the action shows at the right edge); `long` is a
    swipe pulled past the second threshold. */
export type SwipeSlot = 'left-short' | 'left-long' | 'right-short' | 'right-long'
export type SwipeSettings = Record<SwipeSlot, SwipeAction>

export const SWIPE_SLOTS: SwipeSlot[] = ['left-short', 'left-long', 'right-short', 'right-long']
export const SWIPE_ACTIONS: SwipeAction[] = ['none', 'play', 'restart', 'watched', 'search']
/** The names in Preferences. Search is for administrators; for anyone else it does nothing. */
export const SWIPE_ACTION_NAMES: Record<SwipeAction, string> = {
  none: 'Nothing',
  play: 'Play or Resume',
  restart: 'Play From Beginning',
  watched: 'Set Watched or Unwatched',
  search: 'Search (administrators)',
}

export const DEFAULT_SWIPES: SwipeSettings = { 'right-short': 'play', 'right-long': 'restart', 'left-short': 'watched', 'left-long': 'search' }

/** One JSON object with a slot for each swipe. Each slot is checked on its own; the default is kept for any that is missing or unknown. */
export const SWIPES = defineKey<SwipeSettings>(APP_KEYS.swipeActions, DEFAULT_SWIPES, (raw) => {
  const saved = (typeof raw === 'object' && raw !== null ? raw : {}) as Record<string, unknown>
  const out = { ...DEFAULT_SWIPES }
  for (const slot of SWIPE_SLOTS) {
    const v = saved[slot]
    if (SWIPE_ACTIONS.includes(v as SwipeAction)) out[slot] = v as SwipeAction
  }
  return out
})

/** The swipe settings of this browser. needs moss: a per-user preference, kept in this browser for now (as the poster size). */
export const readSwipes = (): SwipeSettings => readStored(SWIPES)

export const saveSwipe = (slot: SwipeSlot, action: SwipeAction) => writeStored(SWIPES, { ...readSwipes(), [slot]: action })

/** The swipe settings, updated when Preferences (or another tab) changes them. */
export const useSwipes = (): SwipeSettings => useStored(SWIPES)[0]
