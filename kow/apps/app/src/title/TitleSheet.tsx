// A title at phone width: `#/title/:id` drawn as a near full-height bottom sheet over the page it was opened from, which
// stays mounted underneath at its scroll position (App.tsx keeps rendering it). On a direct load Home is underneath.
import { createContext, Suspense, useContext, useMemo, useState } from 'react'
import { useParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { Drawer, usePhoneLayout } from '@kow/shared'
import { TitlePage } from './TitlePages'
import { AskedEpisodeContext, type AskedEpisode } from './askedEpisode'
import { useEpisode } from './detail/hooks'
import { EpisodeSheetOpening } from './detail/PhoneEpisode'
import { arrivedByCard, titlePeek } from './transition'
import { titleQuery } from '../queries/titles'
import { BugButton } from '../bug-reports/load'
import './TitleSheet.css'

/** True inside the title sheet: the page draws no top bar, and leaves the scroll to the sheet. */
const InSheet = createContext(false)
export const useInTitleSheet = () => useContext(InSheet)
/** Whether the title draws its phone look: always in the sheet, which stays open when the phone turns, and on the page at phone width. */
export function useTitlePhone(): boolean {
  const narrow = usePhoneLayout()
  return useInTitleSheet() || narrow
}

/** The sheet: no grab bar and no title row, only a round X over the backdrop. It closes by the X, a swipe down from
    the top of the content, Escape, the backdrop, or Back. The episode sheet opens over it. */
export function TitleSheet({ onClose }: { onClose: () => void }) {
  const { id = '' } = useParams()
  const res = useQuery(titleQuery(id))
  const name = res.data ? (res.data.kind === 'movie' ? res.data.movie.title : res.data.series.title) : 'Title'
  // A Continue watching card: the episode's drawer is the one that comes in, and the title's is put in place under it.
  const [asked] = useState(() => { const seen = titlePeek(id); return seen?.episode ? seen : undefined })
  const [first, setFirst] = useState<AskedEpisode['first'] | 'done'>(asked ? 'busy' : 'done')
  // Once the episode's drawer covers the title's, that one stays seen: it shows behind a drag.
  const [covered, setCovered] = useState(false)
  const lost = useEpisode(asked?.episode, !!asked).isError || res.isError
  const opening = asked && (first === 'busy' || first === 'ready') && !lost
  const state = opening || first === 'closed' ? first : undefined
  const episode = useMemo(() => (state ? { first: state, done: () => setFirst('done') } : null), [state])
  // A card that grows into the sheet's picture is the motion: the sheet does not slide in as well.
  return (
    <Drawer variant="bottom" head="float" addressed enter={!asked && !arrivedByCard()} exit={!!asked} title={name} onClose={onClose} className={`td-sheet-page${opening && !covered ? ' td-sheet-page--under' : ''}`}>
      <InSheet.Provider value={true}><AskedEpisodeContext value={episode}><TitlePage /></AskedEpisodeContext></InSheet.Provider>
      {opening && <EpisodeSheetOpening peek={asked} onRest={(resting) => { setFirst(resting ? 'ready' : 'busy'); if (resting) setCovered(true) }} onClose={() => setFirst('closed')} />}
      {__BUG_REPORTS__ && BugButton && <Suspense><BugButton inSheet /></Suspense>}
    </Drawer>
  )
}
