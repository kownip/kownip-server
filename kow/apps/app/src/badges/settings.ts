import { useFollowed } from '../preferences/follow/useFollowed'
import { BADGE_CHOICES, DEFAULT_BADGES, type BadgeSettings } from './model'

/** The badge settings of the person who is signed in. `known` is false until this browser has them (`useFollowed`). */
export function useBadgeSettings(): { settings: BadgeSettings; known: boolean; change: (to: Partial<BadgeSettings>) => void } {
  const { choices, known, change } = useFollowed(BADGE_CHOICES)
  return { settings: { ...DEFAULT_BADGES, ...choices }, known, change: (to) => change(() => to) }
}
