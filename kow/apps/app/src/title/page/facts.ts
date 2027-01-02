// The facts of a title in words: the line under its name, the quiet table at the end, and the people of its crew.
import type { components } from '@kow/shared'
import { seasonsText } from '../detail/model'
import type { Person } from '../episodeCredits'
import type { Details, Title } from './useTitle'

type Credit = components['schemas']['Credit']
type Season = components['schemas']['TitleSeason']

/** The most other names the table lists; a title with more lists none. */
const MAX_NAMES = 4
/** The most people of the crew that stand after the cast. */
const MAX_CREW = 6
/** The jobs they have, the first first. */
const KEY_JOBS = ['Creator', 'Director', 'Screenplay', 'Writer', 'Novel', 'Story', 'Producer', 'Executive Producer', 'Original Music Composer']
const WRITING_JOBS = ['Writer', 'Screenplay', 'Teleplay', 'Story']

/** "2h 15m", or "48m". */
export function formatRuntime(seconds: number | undefined): string | undefined {
  if (!seconds) return undefined
  const m = Math.round(seconds / 60)
  return m >= 60 ? `${Math.floor(m / 60)}h${m % 60 ? ` ${m % 60}m` : ''}` : `${m}m`
}

/** A language code ("ja") as its English name, or the code when the browser does not know it. */
export function languageName(code: string | undefined): string | undefined {
  if (!code) return undefined
  try { return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code } catch { return code }
}

/** "February 18, 2017" from an ISO date, or the text as it is. */
export function longDate(iso: string | undefined): string | undefined {
  if (!iso) return undefined
  const d = new Date(`${iso.slice(0, 10)}T00:00:00Z`)
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString('en-US', { year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC' })
}

/** How long a title is: "2h 15m", "24 episodes" of its one season, or "3 seasons". */
export function lengthText(series: boolean, row: Title | undefined, seasons: readonly Season[]): string | undefined {
  if (!series) return formatRuntime(row?.runtime_s)
  const regular = seasons.filter((s) => s.number > 0)
  const episodes = regular.length === 1 ? regular[0]!.episode_count : undefined
  return episodes ? `${episodes} ${episodes === 1 ? 'episode' : 'episodes'}` : seasonsText(seasons)
}

/** The table, as label and value. What is not known is left out. */
export function titleFacts(row: Title, details: Details | undefined): [string, string][] {
  const series = row.kind === 'series'
  const makers = series ? row.networks : row.production_companies
  const maker = series ? 'Network' : 'Studio'
  const others = [...new Set(row.aliases.map((a) => a.text))].filter((a) => a !== row.title && a !== row.original_title)
  const named = (one: string, jobs: string[]): [string, string] => {
    const names = [...new Set(details?.crew.filter((c) => jobs.includes(c.job)).map((c) => c.name))].slice(0, 3)
    return [names.length > 1 ? `${one}s` : one, names.join(', ')]
  }
  const rows: [string, string | undefined][] = [
    [series ? 'First Aired' : 'Released', longDate(row.date)],
    ['Status', row.status],
    [series ? 'Episode Length' : 'Length', formatRuntime(row.runtime_s)],
    ['Original Language', languageName(row.original_language)],
    [makers.length > 1 ? `${maker}s` : maker, makers.slice(0, 3).join(', ')],
    named('Director', ['Director']),
    named('Writer', WRITING_JOBS),
    ['Original Title', row.original_title === row.title ? undefined : row.original_title],
    ['Other Names', others.length > MAX_NAMES ? undefined : others.join(', ')],
    ['Tagline', row.tagline],
  ]
  return rows.filter((fact): fact is [string, string] => !!fact[1])
}

/** The pages of the title elsewhere. */
export function titleLinks(row: Title | undefined, details: Details | undefined): { label: string; href: string }[] {
  const imdb = details?.external_ids.imdb
  const tmdb = details?.external_ids.tmdb ?? (row?.provider === 'tmdb' ? row.provider_id : undefined)
  return [
    ...(imdb ? [{ label: 'IMDb', href: `https://www.imdb.com/title/${encodeURIComponent(imdb)}/` }] : []),
    ...(tmdb ? [{ label: 'TMDB', href: `https://www.themoviedb.org/${row?.kind === 'series' ? 'tv' : 'movie'}/${encodeURIComponent(tmdb)}` }] : []),
  ]
}

/** The people who made it, one entry each with all their key jobs, the creators and directors first. */
export function keyCrew(crew: readonly Credit[] = []): Person[] {
  const people = new Map<string, Person>()
  for (const job of KEY_JOBS) {
    for (const c of crew.filter((credit) => credit.job === job)) {
      const known = people.get(c.provider_id)
      if (!known) people.set(c.provider_id, { id: c.provider_id, name: c.name, role: job, photo: c.profile_url })
      else if (!known.role.split(', ').includes(job)) known.role += `, ${job}`
    }
  }
  return [...people.values()].slice(0, MAX_CREW)
}
