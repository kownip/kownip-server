// The episode that a Continue watching card opens on a phone. One drawer rises at once: the episode's, with what the card shows of
// it (TitleSheet.tsx). The title's drawer is put in place under it, unseen, and the season list (SeasonList.tsx) takes the episode
// over, in a drawer that is in place at once, when it has the data.
import { createContext, useContext } from 'react'

export interface AskedEpisode {
  /** "busy": the first drawer moves, or a finger is on it. "ready": it stands in its place, so another one can take that place without a
      jump. "closed": the person closed it, and the list does not show the episode. */
  first: 'busy' | 'ready' | 'closed'
  /** The list shows the episode now, or it cannot: the first drawer goes. */
  done: () => void
}

/** Null where no card asked for an episode, and after the list took it over. */
export const AskedEpisodeContext = createContext<AskedEpisode | null>(null)
export const useAskedEpisode = () => useContext(AskedEpisodeContext)
