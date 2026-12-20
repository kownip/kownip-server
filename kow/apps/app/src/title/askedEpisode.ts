// The episode that a Continue watching card opens on a phone. One drawer rises at once: the episode's, with what the card shows of
// it (TitleSheet.tsx). The title's drawer is put in place under it, unseen, and the season list (SeasonList.tsx) takes the episode
// over, in a drawer that is in place at once, when it has the data.
import { createContext, useContext } from 'react'

export interface AskedEpisode {
  /** The first drawer has come in: another one can take its place without a jump. */
  inPlace: boolean
  /** The first drawer goes: the list shows the episode now, or it cannot. */
  done: () => void
}

/** Null where no card asked for an episode, and after the list took it over or the person closed it. */
export const AskedEpisodeContext = createContext<AskedEpisode | null>(null)
export const useAskedEpisode = () => useContext(AskedEpisodeContext)
