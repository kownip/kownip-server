import { useCallback } from 'react'
import { useAuth, useStored, type StoredKey } from '@kow/shared'
import { useFollowsUser } from '../../events/EventStream'
import { PREFS_OWNER } from '../../storageKeys'

/** The choices of the person who is signed in, from the local key of an exact document (`oneKey` in `docs.ts`): only what they
    chose, so a field that is not there has its default. `known` is false until this browser has moss's answer for them: a screen
    then draws nothing that depends on the choices, because it could be something that they turned off. */
export function useFollowed<L extends object>(key: StoredKey<L | null>): { choices: L | null; known: boolean; change: (by: (now: Partial<L>) => Partial<L>) => void } {
  const { state } = useAuth()
  const [saved, save] = useStored(key)
  const [owner] = useStored(PREFS_OWNER)
  const follows = useFollowsUser()
  // Someone else's choices can still be here for the first frame after a sign-in.
  const known = !follows || (saved !== null && state.status === 'signedIn' && owner === state.user.id)
  const change = useCallback((by: (now: Partial<L>) => Partial<L>) => save((now) => ({ ...now, ...by(now ?? {}) }) as L), [save])
  return { choices: known ? saved : null, known, change }
}
