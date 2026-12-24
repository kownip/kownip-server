// What Home shows and in which order: the person's choices, as this browser knows them (`HOME_LAYOUT`).
import { useCallback } from 'react'
import { useAuth, useStored } from '@kow/shared'
import { useFollowsUser } from '../events/EventStream'
import { HOME_LAYOUT, PREFS_OWNER, type HomeLayout } from '../storageKeys'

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
  const { state } = useAuth()
  const [layout, setLayout] = useStored(HOME_LAYOUT)
  const [owner] = useStored(PREFS_OWNER)
  const follows = useFollowsUser()
  // Someone else's layout can still be here for the first frame after a sign-in.
  const known = !follows || (layout !== null && state.status === 'signedIn' && owner === state.user.id)
  const mine = known ? layout : null
  const change = useCallback((by: (now: HomeLayout) => HomeLayout) => setLayout((now) => ({ ...now, ...by(now ?? {}) })), [setLayout])
  return [{
    known,
    heroBanner: mine?.heroBanner ?? true,
    continueWatching: mine?.continueWatching ?? true,
    rowOrder: mine?.rowOrder ?? 'default',
    customOrder: mine?.customOrder ?? NO_ORDER,
  }, change]
}
