import type { QueryClient } from '@tanstack/react-query'
import type { LoadedTitle } from '../queries/titleCalls'
import { episodeQuery, seriesEpisodesQuery, seriesProgressQuery, titleKeys, titleQuery } from '../queries/titles'
import { heroSrc } from './titleImages'

/** Fetch a title and decode its hero picture, so the title page can open complete. Opening a card morphs it into the
    page's hero, and a page that fills in during the morph (words, then a picture, as the answers arrive) flickers.
    `episode`: the episode of the series that opens with it; what its sheet needs is asked for at the same time, not in turn.
    Never rejects: a title that cannot load is the page's own error to show. */
export async function prefetchTitle(client: QueryClient, id: string, episode?: string): Promise<void> {
  if (episode) {
    void client.prefetchQuery(episodeQuery(episode))
    void client.prefetchQuery(seriesEpisodesQuery(id))
    void client.prefetchQuery(seriesProgressQuery(id))
  }
  await client.prefetchQuery(titleQuery(id))
  const t = client.getQueryData<LoadedTitle>(titleKeys.one(id))
  if (!t) return
  const info = t.kind === 'movie' ? t.movie : t.series
  const src = heroSrc(info.backdrop_url ?? info.poster_url)
  if (!src) return
  const img = new Image()
  img.src = src
  await img.decode().catch(() => undefined)
}
