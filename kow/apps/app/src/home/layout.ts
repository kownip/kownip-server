// What Home shows and in which order: the person's choices, as this browser knows them (`HOME_LAYOUT`).
import { useFollowed } from '../preferences/follow/useFollowed'
import { HOME_LAYOUT, type HomeLayout } from '../storageKeys'

export interface HomeChoices {
  /** False until this browser has moss's answer for the person who is signed in. Home then draws no banner and no row,
      because it could be one that the person turned off or put somewhere else. */
  known: boolean
  heroBanner: boolean
  continueWatching: boolean
  rowOrder: 'default' | 'custom'
  /** The person's own order, also while the default order is in use. */
  customOrder: readonly string[]
}

const NO_ORDER: readonly string[] = []

export function useHomeLayout(): [HomeChoices, (change: (now: HomeLayout) => HomeLayout) => void] {
  const { choices: mine, known, change } = useFollowed(HOME_LAYOUT)
  return [{
    known,
    heroBanner: mine?.heroBanner ?? true,
    continueWatching: mine?.continueWatching ?? true,
    rowOrder: mine?.rowOrder ?? 'default',
    customOrder: mine?.customOrder ?? NO_ORDER,
  }, change]
}
