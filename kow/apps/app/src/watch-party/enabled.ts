// Whether Watch Party is on, for each user on this device, kept in localStorage (moss does not know it). On by default; while it
// is off the app opens no Watch Party socket and shows no way into Watch Party.
import { defineKeys, defineTextKey, readStored, useAuth, useStored, writeStored } from '@kow/shared'
import { APP_KEYS } from '../storageKeys'

/** On unless this user turned it off ('false'). A missing or unknown value is on. */
const enabledKey = defineKeys((user) => defineTextKey(APP_KEYS.watchPartyEnabledPrefix + user, true, (v) => v !== 'false', (on) => (on ? 'true' : 'false')))
/** Without a user (signed out) it is on. */
export const watchPartyEnabled = (user: string | null): boolean => !user || readStored(enabledKey(user))

export const setWatchPartyEnabled = (user: string, on: boolean): void => writeStored(enabledKey(user), on)

/** The signed-in user's id as the store keys it, or null. */
export function useUserKey(): string | null {
  const { state } = useAuth()
  return state.status === 'signedIn' ? String(state.user.id) : null
}

/** Whether Watch Party is on for the signed-in user. */
export function useWatchPartyEnabled(): boolean {
  const user = useUserKey()
  const [on] = useStored(enabledKey(user ?? ''))
  return !user || on
}
