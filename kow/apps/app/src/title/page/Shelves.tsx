// The shelves of a title's page: the episodes of a season that no library holds, the trailers, its people, and the titles like this one. Each asks for its own
// content and holds its place with a skeleton, so one that is slow or fails does not touch the others.
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Link } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { Avatar, ChevronIcon, Select, SkeletonBar, getConfig, imageWidthFor, posterSrc, similarTitlesQuery, titleSeasonQuery, type SearchHit, type components } from '@kow/shared'
import { readHeroScale } from '../../cardSize'
import { SideScroll } from '../../SideScroll'
import { topicSearch } from '../../discover/topics'
import { CrewFolds } from '../EpisodeFacts'
import { episodeCredits } from '../episodeCredits'
import { seasonFacts, seasonName } from '../../search/requests'
import { keyCrew } from './facts'
import type { Details } from './useTitle'
import './Shelves.css'

type Season = components['schemas']['TitleSeason']
type Episode = components['schemas']['TitleSeasonEpisodes']['episodes'][number]

/** The widest a poster and the picture of an episode (px) are drawn. */
const POSTER_W = 158
const EPISODE_W = 310

/** A heading, and a row under it that scrolls sideways to the edges of the window. */
export function Shelf({ name, heading, note, busy, children }: { name: string; heading?: ReactNode; note?: ReactNode; busy?: boolean; children: ReactNode }) {
  return (
    <section className="shelf" aria-label={name} aria-busy={busy || undefined}>
      <header><h3>{heading ?? name}</h3>{note && <p>{note}</p>}</header>
      {children}
    </section>
  )
}

const some = (count: number, box: ReactNode) => Array.from({ length: count }, (_, i) => <li key={i} aria-hidden="true">{box}</li>)
const EPISODES_WAIT = some(6, <div className="shelf-ep"><span className="sk" /></div>)
const POSTERS_WAIT = some(12, <div className="shelf-poster"><span className="sk" /></div>)
const PEOPLE_WAIT = some(12, <><i className="avatar-disc" /><b><SkeletonBar width="70%" /></b><span><SkeletonBar width="50%" /></span></>)

function EpisodeCard({ episode }: { episode: Episode }) {
  const [broken, setBroken] = useState(false)
  const still = broken ? undefined : posterSrc(episode.still_url, getConfig().apiBase, imageWidthFor(EPISODE_W * readHeroScale()))
  return (
    <div className="shelf-ep" data-plain={!still || undefined}>
      {still && <img src={still} alt="" loading="lazy" decoding="async" onError={() => setBroken(true)} />}
      <p><small>Episode {episode.number}</small>{episode.name && <b>{episode.name}</b>}{episode.overview && <span>{episode.overview}</span>}</p>
    </div>
  )
}

/** The episodes of a season: of the first one, and with several any other that is picked in the heading. */
export function EpisodeShelf({ id, seasons }: { id: string; seasons: Season[] }) {
  const [picked, setPicked] = useState(seasons[0]!.number)
  const season = seasons.find((s) => s.number === picked) ?? seasons[0]!
  const answer = useQuery(titleSeasonQuery(id, season.number))
  const name = seasonName(season)
  const episodes = answer.data?.episodes
  const items = seasons.map((s) => ({ key: String(s.number), label: seasonName(s), checked: s === season, onSelect: () => setPicked(s.number) }))
  return (
    <Shelf name={name} note={seasonFacts(season)} busy={answer.isPending} heading={seasons.length > 1 ? <Select name="Season" value={name} items={items} className="shelf-season" hideName /> : undefined}>
      {episodes?.length === 0 || answer.isError ? (
        <div className="shelf-none" role={answer.isError ? 'alert' : undefined}>
          {answer.isError ? <>The episodes could not be loaded. <button type="button" className="btn sm" onClick={() => void answer.refetch()}>Try Again</button></> : 'The episodes are not known yet.'}
        </div>
      ) : <SideScroll key={season.number} name={name} className="shelf-row">{episodes ? episodes.map((e) => <li key={e.number}><EpisodeCard episode={e} /></li>) : EPISODES_WAIT}</SideScroll>}
    </Shelf>
  )
}

/** The place of the episodes while the seasons are not known. */
export const EpisodesWait = () => <Shelf name="Episodes" heading={<SkeletonBar width="110px" />} busy><ul className="shelf-row">{EPISODES_WAIT}</ul></Shelf>

function PosterCard({ hit, onOpen }: { hit: SearchHit; onOpen: () => void }) {
  const [broken, setBroken] = useState(false)
  const poster = posterSrc(hit.poster_url, getConfig().apiBase, imageWidthFor(POSTER_W))
  return (
    <button type="button" className="shelf-poster" data-material="tile" aria-label={hit.title} onClick={onOpen}>
      {poster && !broken ? <img src={poster} alt="" loading="lazy" decoding="async" onError={() => setBroken(true)} /> : <b>{hit.title}</b>}
    </button>
  )
}

/** The titles whose row was unfolded: it is still so when the person comes back to one of them. */
const unfolded = new Set<string>()

/** The titles that TMDB recommends beside this one, in one row. It is folded: it ends in the dark, and a press anywhere on it unfolds it sideways.
    Its last box opens the page of Discover with more of the same kind. Without any, or when that fails, there is no shelf. */
export function SimilarShelf({ id, onOpen }: { id: string; onOpen: (hit: SearchHit) => void }) {
  const answer = useQuery(similarTitlesQuery(id))
  const [open, setOpen] = useState(() => unfolded.has(id))
  const box = useRef<HTMLDivElement>(null)
  const pressed = useRef(false)
  // The button that had the focus is gone: the first title takes it.
  useLayoutEffect(() => { if (open && pressed.current) box.current?.querySelector<HTMLElement>('.shelf-poster')?.focus({ preventScroll: true }) }, [open])
  if (answer.isPending) return <SimilarWait />
  const { items = [], more } = answer.data ?? {}
  if (!items.length) return null
  return (
    <Shelf name="More Like This">
      <div ref={box} className="shelf-fold" data-open={open || undefined}>
        <div inert={!open}>
          <SideScroll name="More Like This" className="shelf-row">
            {items.map((hit) => <li key={hit.id}><PosterCard hit={hit} onOpen={() => onOpen(hit)} /></li>)}
            {more && <li><Link className="shelf-poster shelf-more" data-material="control" to={`/discover?${topicSearch(more.topic)}`}><b>{more.title}</b><span>Open in Discover<ChevronIcon /></span></Link></li>}
          </SideScroll>
        </div>
        {!open && <button type="button" className="shelf-unfold" data-press="none" aria-expanded={false} onClick={() => { unfolded.add(id); pressed.current = true; setOpen(true) }}><span>Show More<ChevronIcon /></span></button>}
      </div>
    </Shelf>
  )
}

export const SimilarWait = () => <Shelf name="More Like This" busy><ul className="shelf-row">{POSTERS_WAIT}</ul></Shelf>

/** The cast, then the key crew, and the whole crew folded under them. */
export function PeopleShelf({ details }: { details: Details }) {
  const { cast, guests } = episodeCredits(details.cast)
  const people = [...cast, ...guests, ...keyCrew(details.crew)]
  if (people.length === 0) return null
  return (
    <Shelf name="Cast & Crew">
      <SideScroll name="Cast & Crew" className="shelf-row shelf-people">
        {people.map((p, i) => <li key={`${p.id} ${i}`}><Avatar name={p.name} src={posterSrc(p.photo, getConfig().apiBase, 320)} /><b>{p.name}</b>{p.role && <span>{p.role}</span>}</li>)}
      </SideScroll>
      <CrewFolds credits={details} />
    </Shelf>
  )
}

export const PeopleWait = () => <Shelf name="Cast & Crew" busy><ul className="shelf-row shelf-people">{PEOPLE_WAIT}</ul></Shelf>
