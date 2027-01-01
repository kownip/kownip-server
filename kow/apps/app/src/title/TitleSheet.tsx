// A title on a touch screen: `#/title/:id` drawn over the page it was opened from, which stays mounted underneath at its scroll position
// (App.tsx keeps rendering it). On a phone it is a near full-height bottom sheet; on a tablet it is a page that comes in from the right. On
// a direct load Home is underneath.
import { createContext, Suspense, useContext, useEffect, useEffectEvent, useMemo, useState } from 'react'
import { useParams, useSearchParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { afterSilence, Drawer, reducedMotion, usePhoneLayout } from '@kow/shared'
import { TitlePage } from './TitlePages'
import { AskedEpisodeContext, askEpisode, episodeShown, type AskedEpisode } from './askedEpisode'
import { useEpisode } from './detail/hooks'
import { EpisodeSheetOpening } from './detail/PhoneEpisode'
import { arrivedByCard, titlePeek } from './transition'
import { titleQuery } from '../queries/titles'
import { BugButton } from '../bug-reports/load'
import './TitleSheet.css'

/** What the title is drawn in: the phone's sheet or the tablet's page. Both draw no top bar and scroll by themselves. Null on a page of its
    own (a window with a mouse). */
const Inside = createContext<'sheet' | 'page' | null>(null)
export const useInTitleSheet = () => useContext(Inside) !== null
/** The classes of the title's outermost element for where it is drawn. */
export const useTitleFrame = () => { const inside = useContext(Inside); return inside === 'page' ? ' td--sheet td--page' : inside ? ' td--sheet' : '' }
/** Whether the title draws its phone look: always in the sheet, which stays open when the phone turns, and on the page at phone width. */
export function useTitlePhone(): boolean {
  const narrow = usePhoneLayout()
  return useInTitleSheet() || narrow
}

/** How long a title is seen before its episode comes, where nothing moves (reduced motion). Else its own movement is that time. */
const SEEN_MS = 400
/** The player has no page under a title: its Back does not slide the title out. */
const slidesFor = (hash: string) => !hash.startsWith('#/watch/')

/** `page`: the whole screen of a tablet, with a round Back and the swipe to the right. Else the phone's sheet: no title row, only a round X
    over the backdrop, closed by the X, a swipe down from the top of the content, Escape, the backdrop, or Back. `placed`: it stands there at
    once (a load, or Back from the player). The episode's page opens over it. */
export function TitleSheet({ onClose, page = false, placed = false }: { onClose: () => void; page?: boolean; placed?: boolean }) {
  const { id = '' } = useParams()
  const address = useSearchParams()[0].get('episode')
  const res = useQuery(titleQuery(id))
  const name = res.data ? (res.data.kind === 'movie' ? res.data.movie.title : res.data.series.title) : titlePeek(id)?.title ?? 'Title'
  const [asked] = useState(() => askEpisode(id, address))
  const [first, setFirst] = useState<AskedEpisode['first'] | 'done'>(asked ? 'waiting' : 'done')
  const [stands, setStands] = useState(false)
  const [found, setFound] = useState(false)
  useEffect(() => { if (asked) episodeShown() }, [asked])
  const lost = useEpisode(asked?.episode, !!asked).isError || res.isError
  // The title stands, and no finger is on it: the episode comes. The list brings it when it can, so that its page has everything at once.
  const come = useEffectEvent(() => setFirst(found || !asked?.peek ? 'list' : 'busy'))
  const comes = first === 'waiting' && stands
  useEffect(() => {
    if (!comes) return
    return afterSilence(reducedMotion() && !placed ? SEEN_MS : 0, come)
  }, [comes, placed])
  const episode = asked?.episode
  const state = lost && first !== 'closed' ? 'done' : first
  const context = useMemo(() => (episode && state !== 'done' ? { episode, first: state, placed, found: () => setFound(true), done: () => setFirst('done') } : null), [episode, state, placed])
  // A card that grows into the sheet's picture is the motion: the sheet does not slide in as well.
  return (
    <Drawer variant={page ? 'page' : 'bottom'} head="float" addressed leavesFor={slidesFor} enter={!placed && !arrivedByCard()} exit={page || !!asked} title={name} onClose={onClose} onRest={setStands} className="td-sheet-page">
      <Inside.Provider value={page ? 'page' : 'sheet'}><AskedEpisodeContext value={context}><TitlePage /></AskedEpisodeContext></Inside.Provider>
      {asked?.peek && (state === 'busy' || state === 'ready') && <EpisodeSheetOpening peek={asked.peek} onRest={(resting) => setFirst(resting ? 'ready' : 'busy')} onClose={() => setFirst('closed')} />}
      {__BUG_REPORTS__ && BugButton && <Suspense><BugButton inSheet /></Suspense>}
    </Drawer>
  )
}
