// The episode that a title opens with on a touch screen: one that a Continue watching card asks for, or the address (`?episode=`). The
// title's page comes in first. Then the episode's page comes in over it by itself: with what the card shows (TitleSheet.tsx), and the
// season list (SeasonList.tsx) takes its place when it has the data, or at once in its own page when the data is there already.
import { createContext, useContext } from 'react'
import { startedOn } from '@kow/shared'
import { titlePeek, type Peek } from './transition'

export interface AskedEpisode {
  episode: string
  /** "waiting": the title comes in. "list": the title stands, and the list opens the episode as soon as it can. "busy": the page with what
      the card shows moves, or a finger is on it. "ready": that page stands in its place, so the list's page can take its place without a
      jump. "closed": the person closed it, and the list does not show the episode. */
  first: 'waiting' | 'list' | 'busy' | 'ready' | 'closed'
  /** The app was loaded on this address: nothing moves. */
  placed: boolean
  /** The list has the episode. */
  found: () => void
  /** The list shows the episode now, or it cannot: the first page goes. */
  done: () => void
}

/** Null where nothing asked for an episode, and after the list took it over. */
export const AskedEpisodeContext = createContext<AskedEpisode | null>(null)
export const useAskedEpisode = () => useContext(AskedEpisodeContext)

interface Entry { key?: string; episodeShown?: boolean }

/** The episode that title `id` opens with: the card's, else the address's, once for each history entry. Coming back from the player shows the
    title alone; a reload with the episode open shows it again. */
export function askEpisode(id: string, address: string | null): { episode: string; peek?: Peek } | undefined {
  const peek = titlePeek(id)
  if (peek?.episode) return { episode: peek.episode, peek }
  if (!address) return undefined
  if ((window.history.state as Entry | null)?.episodeShown && startedOn() === null) return undefined
  return { episode: address }
}

/** Notes on the history entry that its episode was shown. */
export function episodeShown() {
  const state = window.history.state as Entry | null
  if (state?.key && !state.episodeShown) window.history.replaceState({ ...state, episodeShown: true }, '')
}

/** What the address bar shows while an episode's page is open. */
export const episodeAddress = (title: string, episode: string) => `#/title/${title}?episode=${encodeURIComponent(episode)}`
