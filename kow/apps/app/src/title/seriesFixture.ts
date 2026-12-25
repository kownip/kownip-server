import type { components } from '@kow/shared'

/** moss answers for one series, for tests that open a title page: "Ashfall Tapes" (id `t1`), three seasons of ten
    episodes, one file each. Episode ids are `t1-s2-e4`. The viewer has watched everything before S2 E4 and is 38%
    into it. `seriesFixtureAnswer` returns the answer for a request path, or `undefined` for a path it does not own. */

type Episode = components['schemas']['Episode']
type SeriesEpisode = components['schemas']['SeriesEpisodeItem'] & { id: string; files: VideoFile[] }
type VideoFile = components['schemas']['VideoFile']
type Progress = components['schemas']['Progress']

const SERIES_ID = 't1'
const SEASONS = 3
const MINUTES = 54
const OVERVIEW = 'A quiet harvest turns tense when an old debt is called in, and everyone in the valley has to decide whose side they are on before the first frost.'
const NAMES = ['The Gleaning', 'Windfall', 'Pressing Season', 'The Pressing', 'Lees', 'Graft', 'Cold Store', 'Last of the Year', 'Thaw', 'Bud Break']
const RESUME = { season: 2, episode: 4, fraction: 0.38 }

const seriesFile: VideoFile = {
  id: 'file-1', container: 'mkv', duration_ms: MINUTES * 60_000, size: 2_400_000_000, playable: true,
  tracks: [
    { type: 'video', number: 0, codec: 'h264', width: 1920, height: 1080, default: true, forced: false },
    { type: 'audio', number: 1, codec: 'ac3', channels: 6, language: 'en', default: true, forced: false },
    { type: 'subtitle', number: 2, codec: 'subrip', language: 'en', default: false, forced: false },
    { type: 'subtitle', number: 3, codec: 'subrip', language: 'es', default: false, forced: false },
  ],
}

export const seriesAnswer = (extra: object = {}) => ({
  id: SERIES_ID, library_id: 'l1', title: 'Ashfall Tapes', original_title: 'Ashfall Tapes', original_language: 'en', year: 2024, status: 'Continuing',
  overview: OVERVIEW, tagline: '', homepage: '', content_rating: 'TV-MA', adult: false, ratings: [], genres: ['Drama', 'Mystery'], keywords: [],
  production_companies: [], production_countries: [], spoken_languages: [], match_status: 'matched', external_ids: {}, added_at: '',
  first_air_date: '', networks: [], poster_url: `/api/v1/images/${SERIES_ID}`,
  seasons: Array.from({ length: SEASONS }, (_, i) => ({ id: `${SERIES_ID}-s${i + 1}`, series_id: SERIES_ID, number: i + 1, episode_count: 10, available_count: 10, title: '', overview: '', air_date: '', added_at: '', updated_at: '' })),
  ...extra,
})

const episodeFields = (season: number, number: number) => ({
  id: `${SERIES_ID}-s${season}-e${number}`, season_id: `${SERIES_ID}-s${season}`, series_id: SERIES_ID, season_number: season, number,
  title: NAMES[(number - 1) % NAMES.length]!, overview: OVERVIEW, air_date: '2024-03-14', runtime_s: (MINUTES + number) * 60,
  match_status: 'matched', files: [seriesFile], added_at: '',
})

const episode = (season: number, number: number): SeriesEpisode => ({ ...episodeFields(season, number), availability: 'available', playable: true })

const episodes = (season: number) => Array.from({ length: 10 }, (_, i) => episode(season, i + 1))

function progress(id: string): Progress | null {
  const [, s, e] = id.split('-')
  if (!s || !e) return null
  const here = Number(s.slice(1)) * 100 + Number(e.slice(1))
  const mark = RESUME.season * 100 + RESUME.episode
  const total = (MINUTES + Number(e.slice(1))) * 60_000
  if (here < mark) return { item_id: id, position_ms: total, duration_ms: total, watched: true, updated_at: '' }
  return here === mark ? { item_id: id, position_ms: Math.round(total * RESUME.fraction), duration_ms: total, watched: false, updated_at: '' } : null
}

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })

export function seriesFixtureAnswer(path: string): Response | undefined {
  if (path.endsWith(`/api/v1/items/${SERIES_ID}`)) return json({ kind: 'series', series: seriesAnswer() })
  if (path.endsWith(`/api/v1/series/${SERIES_ID}`)) return json(seriesAnswer())
  if (path.includes(`/api/v1/series/${SERIES_ID}/episodes`)) {
    const seasons = Array.from({ length: SEASONS }, (_, i) => ({ id: `${SERIES_ID}-s${i + 1}`, number: i + 1, title: '', episode_count: 10, available_count: 10 }))
    return json({ seasons, items: seasons.flatMap((s) => episodes(s.number)) })
  }
  if (path.includes(`/api/v1/series/${SERIES_ID}/progress`)) {
    const items = Array.from({ length: SEASONS }, (_, i) => episodes(i + 1)).flat().flatMap((ep) => {
      const p = progress(ep.id)
      return p ? [{ episode_id: ep.id, position_ms: p.position_ms, duration_ms: p.duration_ms, watched: p.watched }] : []
    })
    return json({ items })
  }
  if (path.includes(`/api/v1/series/${SERIES_ID}/languages`)) return json({ audio: ['en'], subtitle: ['en', 'es'] })
  if (/\/api\/v1\/me\/preferences\/[^/?]*t1/.test(path)) return json({ error: { code: 'not_found', message: 'no saved choice' } }, 404)
  const ep = /\/api\/v1\/(episodes|items)\/t1-s(\d+)-e(\d+)(?:\?|$)/.exec(path)
  if (ep) {
    const episode = { ...episodeFields(Number(ep[2]), Number(ep[3])), library_id: 'l1', absolute_number: 1, cast: [], crew: [], external_ids: {}, metadata_updated_at: '' } satisfies Episode
    return json(ep[1] === 'items' ? { kind: 'episode', episode } : episode)
  }
  const item = /\/api\/v1\/items\/(t1-s\d+-e\d+)\/progress/.exec(path)
  if (item) { const p = progress(item[1]!); return p ? json(p) : json({ error: { code: 'not_found', message: 'no progress' } }, 404) }
  return undefined
}
