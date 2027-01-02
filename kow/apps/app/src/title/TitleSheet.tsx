// A title on a touch screen: `#/title/:id` (or `#/discover/:id`) drawn over the page it was opened from, which stays mounted underneath at its scroll position
// (App.tsx keeps rendering it). On a phone it is a near full-height bottom sheet; on a tablet it is a page that comes in from the right. On
// a direct load Home is underneath.
import { Suspense, useEffect, useEffectEvent, useMemo, useState } from 'react'
import { useLocation, useParams, useSearchParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { afterSilence, Drawer, reducedMotion } from '@kow/shared'
import { TitlePage } from './TitlePages'
import { InsideTitleSheet, PageActions } from './titleFrame'
import { foundOf } from './found'
import { AskedEpisodeContext, askEpisode, episodeShown, type AskedEpisode } from './askedEpisode'
import { useEpisode } from './detail/hooks'
import { EpisodePageOpening } from './detail/EpisodePage'
import { arrivedByCard, titlePeek } from './transition'
import { titleQuery } from '../queries/titles'
import { BugButton } from '../bug-reports/load'
import './TitleSheet.css'

/** How long a title is seen before its episode comes, where nothing moves (reduced motion). Else its own movement is that time. */
const SEEN_MS = 400
/** The player has no page under a title: its Back does not slide the title out. */
const slidesFor = (hash: string) => !hash.startsWith('#/watch/')

/** `page`: the whole screen of a tablet, with a round Back and the swipe to the right. Else the phone's sheet: no title row, only a round X
    over the backdrop, closed by the X, a swipe down from the top of the content, Escape, the backdrop, or Back. `placed`: it stands there at
    once (a load, or Back from the player). The episode's page opens over it. */
export function TitleSheet({ onClose, page = false, placed = false, discovery = false }: { onClose: () => void; page?: boolean; placed?: boolean; discovery?: boolean }) {
  const { id = '' } = useParams()
  const address = useSearchParams()[0].get('episode')
  const res = useQuery({ ...titleQuery(id), enabled: !discovery })
  const known = foundOf(useLocation().state)
  /** The place at the top right for the title's "…" (TitleMenu.tsx). */
  const [bar, setBar] = useState<HTMLElement | null>(null)
  const name = res.data ? (res.data.kind === 'movie' ? res.data.movie.title : res.data.series.title) : known?.title ?? titlePeek(id)?.title ?? 'Title'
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
    <Drawer variant={page ? 'page' : 'bottom'} head="float" addressed leavesFor={slidesFor} enter={!placed && !arrivedByCard()} exit={page || !!asked} title={name} onClose={onClose} onRest={setStands} className="td-sheet-page" actions={<span ref={setBar} />}>
      <InsideTitleSheet value={page ? 'page' : 'sheet'}><PageActions value={bar}><AskedEpisodeContext value={context}><TitlePage discovery={discovery} /></AskedEpisodeContext></PageActions></InsideTitleSheet>
      {asked?.peek && (state === 'busy' || state === 'ready') && <EpisodePageOpening peek={asked.peek} onRest={(resting) => setFirst(resting ? 'ready' : 'busy')} onClose={() => setFirst('closed')} />}
      {__BUG_REPORTS__ && BugButton && <Suspense><BugButton inSheet /></Suspense>}
    </Drawer>
  )
}
