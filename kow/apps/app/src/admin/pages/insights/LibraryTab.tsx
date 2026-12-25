import { Tile } from '@kow/shared'
import { useInsightsLibrary } from '../../api/queries/insights'
import { CHART_COLOR, ColumnChart } from '../../components/charts'
import { Rows } from '../../components/Rows'
import { CARD_ABOUT, CoverageBody, DecadesBody, FirstPlayBody, GenresBody, RatingsBody } from './cardBodies'
import { Card, CardEmpty, Item, Kpis, Pair, TabBody, TitleLink, type TabProps } from './InsightsParts'
import { BUCKET_WORD, bucketNames, count, countTick, formatDuration, shareOf } from './insightsModel'
import { dateText } from '../../dates'
import { formatBytes } from '../../../bytes'

/** How the library grows and how much of it people watch. */
export function LibraryTab({ filters, all }: TabProps) {
  const query = useInsightsLibrary(filters)
  return (
    <TabBody query={query} what="the library figures" all={all}>
      {(data) => {
        const { summary, range } = data
        const names = bucketNames(range)
        const per = BUCKET_WORD[range.bucket].toLowerCase()
        return (
          <>
            <Kpis about="A title is a movie or a show. A show counts as played when any of its episodes was played.">
              <Tile label="Titles played" value={count(summary.titles_played)} note="With a play in this range" />
              <Tile label="Titles added" value={count(summary.added)} note={`${count(summary.added_played)} played since (${shareOf(summary.added_played, summary.added)})`} />
              <Tile
                label="Time to first play"
                value={summary.median_first_play_ms === null ? '—' : formatDuration(summary.median_first_play_ms)}
                note={summary.median_first_play_ms === null ? 'No title added in this range was played' : 'Median, for titles added in this range'}
              />
              <Tile
                label="Never started"
                value={count(summary.never_started)}
                note={range.history_since ? `No playback since ${dateText(range.history_since, range.tz)}` : 'No playback recorded yet'}
              />
            </Kpis>
            <Card title="Coverage" about={CARD_ABOUT.coverage()} pin="coverage">
              <CoverageBody items={data.coverage} />
            </Card>
            <Pair>
              <Card title="Plays by genre" about={CARD_ABOUT.genres()} pin="genres">
                <GenresBody items={data.genres} />
              </Card>
              <Card title="Titles added" about={`Movies and shows added to the library per ${per}. The tooltip and the table also give the episodes and the size of the video files added.`}>
                <ColumnChart
                  label={`Movies and shows added per ${per}`}
                  category={BUCKET_WORD[range.bucket]}
                  series={[{ id: 'movies', name: 'Movies', color: CHART_COLOR.movies }, { id: 'shows', name: 'Shows', color: CHART_COLOR.shows }]}
                  columns={data.added.map((b) => ({
                    key: b.start,
                    label: names.short(b.start),
                    long: names.long(b.start),
                    values: [b.movies, b.shows],
                    extra: [{ name: 'Episodes', value: count(b.episodes) }, { name: 'Size', value: formatBytes(b.bytes) }],
                  }))}
                  format={count}
                  tick={countTick}
                  empty="Nothing was added to the library in this range."
                />
              </Card>
            </Pair>
            <Pair>
              <Card title="Time to first play" about={CARD_ABOUT['first-play']()} pin="first-play">
                <FirstPlayBody items={data.first_play} />
              </Card>
              <Card title="Plays by content rating" about={CARD_ABOUT.ratings()} pin="ratings">
                <RatingsBody items={data.ratings} />
              </Card>
            </Pair>
            <Card title="Plays by release decade" about={CARD_ABOUT.decades()} pin="decades">
              <DecadesBody items={data.decades} />
            </Card>
            <Card title="Newest unplayed" about="The 10 newest movies and shows that nobody has started.">
              {data.unplayed.length === 0 ? (
                <CardEmpty>Every title has been started at least once.</CardEmpty>
              ) : (
                <Rows label="Newest unplayed titles">
                  {data.unplayed.map((u) => (
                    <Item
                      key={`${u.title.kind}-${u.title.id}`}
                      name={<TitleLink title={u.title} />}
                      desc={u.title.kind === 'movie' ? 'Movie' : 'Show'}
                      end={<time className="ins-muted ins-value" dateTime={u.added_at}>Added {dateText(u.added_at)}</time>}
                    />
                  ))}
                </Rows>
              )}
            </Card>
          </>
        )
      }}
    </TabBody>
  )
}
