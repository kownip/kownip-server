// What a room with no title says under "No title yet".
import { useQuery } from '@tanstack/react-query'
import { librariesQuery, useAuth } from '@kow/shared'
import { noLibraryText } from '../search/requests'
import { findMe, hostOf, isHostLike } from './roster'
import { useWatchParty } from './useWatchParty'

/** Why this person has no title to play at all: they see no library. Null when they see one, and while that is not known. */
export function useNoLibrary(): string | null {
  const { state } = useAuth()
  const libraries = useQuery({ ...librariesQuery(), staleTime: 60_000 }).data
  return libraries?.items.length === 0 ? noLibraryText('any', state.status === 'signedIn' && state.user.is_admin) : null
}

/** Who picks the title: this person (or why they cannot), or the host. */
export function useNoTitleHint(): string {
  const watchParty = useWatchParty()!
  const none = useNoLibrary()
  if (isHostLike(watchParty.room!, findMe(watchParty))) return none ?? 'Play any title to watch it here.'
  return `${hostOf(watchParty.room!, watchParty.members)?.name ?? 'The host'} picks what to watch.`
}
