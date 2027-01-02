// What a list knows of a title before its page has read it: the search result, the poster on Discover, the request. It travels in the history
// entry, so Back and a reload have it again.
import type { NavigateFunction } from 'react-router'
import { searchHitPath, type SearchHit, type components } from '@kow/shared'
import { showTitle } from './transition'

export type CardHit = Pick<SearchHit, 'id' | 'kind' | 'title' | 'year' | 'poster_url' | 'library_namesake'>
export type Found = Omit<CardHit, 'id'> & {
  /** How close the title is to what the person watches, and the watched titles that lead to it. Only Discover knows it. */
  match?: components['schemas']['DiscoverMatch']
}

/** The page of a title that no library has to hold, by its metadata id. */
export const foundPath = (id: string) => `/discover/${encodeURIComponent(id)}`

/** What a list gives to the page of a title, as the router state of its link. */
export const foundState = ({ kind, title, year, poster_url, library_namesake, match }: Found) => ({ found: { kind, title, year, poster_url, library_namesake, match } satisfies Found })

/** Opens the page of a title from a list: a library's own page, or the page of a title that no library holds. */
export function openFound(navigate: NavigateFunction, hit: CardHit & Pick<Found, 'match'> & { discovery?: boolean }) {
  const path = hit.discovery ? foundPath(hit.id) : searchHitPath({ id: hit.id, kind: hit.kind } as SearchHit)
  if (path) showTitle(navigate, path, { state: foundState(hit) })
}

export const foundOf = (state: unknown): Found | undefined => (state as { found?: Found } | null)?.found
