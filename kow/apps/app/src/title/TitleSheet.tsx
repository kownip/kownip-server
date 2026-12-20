// A title at phone width: `#/title/:id` drawn as a near full-height bottom sheet over the page it was opened from, which
// stays mounted underneath at its scroll position (App.tsx keeps rendering it). On a direct load Home is underneath.
import { createContext, Suspense, useContext, useMemo, useState } from 'react'
import { useParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { Drawer } from '@kow/shared'
import { TitlePage } from './TitlePages'
import { AskedEpisodeContext } from './askedEpisode'
import { useEpisode } from './detail/hooks'
import { EpisodeSheetOpening } from './detail/PhoneEpisode'
import { arrivedByCard, titlePeek } from './transition'
import { titleQuery } from '../queries/titles'
import { BugButton } from '../bug-reports/load'
import './TitleSheet.css'

/** True inside the title sheet: the page draws no top bar, and leaves the scroll to the sheet. */
const InSheet = createContext(false)
export const useInTitleSheet = () => useContext(InSheet)

/** The sheet: no grab bar and no title row, only a round X over the backdrop. It closes by the X, a swipe down from
    the top of the content, Escape, the backdrop, or Back. The episode sheet opens over it. */
export function TitleSheet({ onClose }: { onClose: () => void }) {
  const { id = '' } = useParams()
  const res = useQuery(titleQuery(id))
  const name = res.data ? (res.data.kind === 'movie' ? res.data.movie.title : res.data.series.title) : 'Title'
  // A Continue watching card: the episode's drawer is the one that comes in, and the title's is put in place under it.
  const [asked] = useState(() => { const seen = titlePeek(id); return seen?.episode ? seen : undefined })
  const [step, setStep] = useState<'rising' | 'inPlace' | 'done'>(asked ? 'rising' : 'done')
  const lost = useEpisode(asked?.episode, !!asked).isError || res.isError
  const opening = asked && step !== 'done' && !lost
  const inPlace = step === 'inPlace'
  const episode = useMemo(() => (opening ? { inPlace, done: () => setStep('done') } : null), [opening, inPlace])
  // A card that grows into the sheet's picture is the motion: the sheet does not slide in as well.
  return (
    <Drawer variant="bottom" head="float" enter={!asked && !arrivedByCard()} exit={!!asked} title={name} onClose={onClose} className={`td-sheet-page${opening && !inPlace ? ' td-sheet-page--under' : ''}`}>
      <InSheet.Provider value={true}><AskedEpisodeContext value={episode}><TitlePage /></AskedEpisodeContext></InSheet.Provider>
      {opening && <EpisodeSheetOpening peek={asked} onEntered={() => setStep((now) => (now === 'rising' ? 'inPlace' : now))} onClose={() => setStep('done')} />}
      {__BUG_REPORTS__ && BugButton && <Suspense><BugButton inSheet /></Suspense>}
    </Drawer>
  )
}
