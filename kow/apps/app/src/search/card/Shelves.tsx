// The shelves under the hero: the episodes of a season, the trailers, the titles like this one, and its people. Each asks for its own
// content and holds its place with a skeleton, so one that is slow or fails does not touch the others.
import { useState, type ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Avatar, Select, SkeletonBar, getConfig, imageWidthFor, posterSrc, similarTitlesQuery, titleSeasonQuery, type SearchHit, type components } from '@kow/shared'
import { readHeroScale } from '../../cardSize'
import { SideScroll } from '../../SideScroll'
import { CrewFolds } from '../../title/EpisodeFacts'
import { episodeCredits } from '../../title/episodeCredits'
import { seasonFacts, seasonName } from '../requests'
import { keyCrew } from './facts'
import type { Details, TitleModel } from './useTitle'
import './Shelves.css'

type Season = components['schemas']['TitleSeason']
type Episode = components['schemas']['TitleSeasonEpisodes']['episodes'][number]

/** The widest a poster and the picture of an episode (px) are drawn. */
const POSTER_W = 158
const EPISODE_W = 310

/** A heading, and a row under it that scrolls sideways to the edges of the window. */
export function Shelf({ name, heading, note, busy, children }: { name: string; heading?: ReactNode; note?: ReactNode; busy?: boolean; children: ReactNode }) {
  return (
    <section className="rqs" aria-label={name} aria-busy={busy || undefined}>
      <header><h3>{heading ?? name}</h3>{note && <p>{note}</p>}</header>
      {children}
    </section>
  )
}

const some = (count: number, box: ReactNode) => Array.from({ length: count }, (_, i) => <li key={i} aria-hidden="true">{box}</li>)
const EPISODES_WAIT = some(6, <div className="rqs-ep"><span className="sk" /></div>)
const POSTERS_WAIT = some(12, <div className="rqs-poster"><span className="sk" /></div>)
const PEOPLE_WAIT = some(12, <><i className="avatar-disc" /><b><SkeletonBar width="70%" /></b><span><SkeletonBar width="50%" /></span></>)

function EpisodeCard({ episode }: { episode: Episode }) {
  const [broken, setBroken] = useState(false)
  const still = broken ? undefined : posterSrc(episode.still_url, getConfig().apiBase, imageWidthFor(EPISODE_W * readHeroScale()))
  return (
    <div className="rqs-ep" data-plain={!still || undefined}>
      {still && <img src={still} alt="" loading="lazy" decoding="async" onError={() => setBroken(true)} />}
      <p><small>Episode {episode.number}</small>{episode.name && <b>{episode.name}</b>}{episode.overview && <span>{episode.overview}</span>}</p>
    </div>
  )
}

/** The episodes of a season: of the first one, and with several any other that is picked in the heading. */
export function EpisodeShelf({ id, seasons, heldOf }: { id: string; seasons: Season[]; heldOf: TitleModel['heldOf'] }) {
  const [picked, setPicked] = useState(seasons[0]!.number)
  const season = seasons.find((s) => s.number === picked) ?? seasons[0]!
  const answer = useQuery(titleSeasonQuery(id, season.number))
  const held = heldOf(season.number)
  const name = seasonName(season)
  const note = held ? [`${held.available_count} of ${held.episode_count} episodes in your library`, season.air_date?.slice(0, 4)].filter(Boolean).join(' · ') : seasonFacts(season)
  const episodes = answer.data?.episodes
  const items = seasons.map((s) => ({ key: String(s.number), label: seasonName(s), checked: s === season, onSelect: () => setPicked(s.number) }))
  return (
    <Shelf name={name} note={note} busy={answer.isPending} heading={seasons.length > 1 ? <Select name="Season" value={name} items={items} className="rqs-season" hideName /> : undefined}>
      {episodes?.length === 0 || answer.isError ? (
        <div className="rqs-none" role={answer.isError ? 'alert' : undefined}>
          {answer.isError ? <>The episodes could not be loaded. <button type="button" className="btn sm" onClick={() => void answer.refetch()}>Try Again</button></> : 'The episodes are not known yet.'}
        </div>
      ) : <SideScroll key={season.number} name={name} className="rqs-row">{episodes ? episodes.map((e) => <li key={e.number}><EpisodeCard episode={e} /></li>) : EPISODES_WAIT}</SideScroll>}
    </Shelf>
  )
}

/** The place of the episodes while the seasons are not known. */
export const EpisodesWait = () => <Shelf name="Episodes" heading={<SkeletonBar width="110px" />} busy><ul className="rqs-row">{EPISODES_WAIT}</ul></Shelf>

function PosterCard({ hit, onOpen }: { hit: SearchHit; onOpen: () => void }) {
  const [broken, setBroken] = useState(false)
  const poster = posterSrc(hit.poster_url, getConfig().apiBase, imageWidthFor(POSTER_W))
  return (
    <button type="button" className="rqs-poster" data-material="tile" aria-label={hit.title} onClick={onOpen}>
      {poster && !broken ? <img src={poster} alt="" loading="lazy" decoding="async" onError={() => setBroken(true)} /> : <b>{hit.title}</b>}
    </button>
  )
}

/** The titles that TMDB recommends beside this one. Without any, or when that fails, there is no shelf. */
export function SimilarShelf({ id, onOpen }: { id: string; onOpen: (hit: SearchHit) => void }) {
  const answer = useQuery(similarTitlesQuery(id))
  if (answer.isPending) return <SimilarWait />
  if (!answer.data?.items.length) return null
  return (
    <Shelf name="More Like This">
      <SideScroll name="More Like This" className="rqs-row">{answer.data.items.map((hit) => <li key={hit.id}><PosterCard hit={hit} onOpen={() => onOpen(hit)} /></li>)}</SideScroll>
    </Shelf>
  )
}

export const SimilarWait = () => <Shelf name="More Like This" busy><ul className="rqs-row">{POSTERS_WAIT}</ul></Shelf>

/** The cast, then the key crew, and the whole crew folded under them. */
export function PeopleShelf({ details }: { details: Details }) {
  const { cast, guests } = episodeCredits(details.cast)
  const people = [...cast, ...guests, ...keyCrew(details.crew)]
  if (people.length === 0) return null
  return (
    <Shelf name="Cast & Crew">
      <SideScroll name="Cast & Crew" className="rqs-row rqs-people">
        {people.map((p, i) => <li key={`${p.id} ${i}`}><Avatar name={p.name} src={posterSrc(p.photo, getConfig().apiBase, 320)} /><b>{p.name}</b>{p.role && <span>{p.role}</span>}</li>)}
      </SideScroll>
      <CrewFolds credits={details} />
    </Shelf>
  )
}

export const PeopleWait = () => <Shelf name="Cast & Crew" busy><ul className="rqs-row rqs-people">{PEOPLE_WAIT}</ul></Shelf>
