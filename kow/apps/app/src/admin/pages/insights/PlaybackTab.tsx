import { useState } from 'react'
import { Segmented, Tile } from '@kow/shared'
import { useInsightsPlayback, type InsightsPlayback } from '../../api/queries/insights'
import { CHART_COLOR, ColumnChart, Heatmap, LineChart, durationTicks, type ChartSeries, type Column } from '../../components/charts'
import { CARD_ABOUT, ViewingTimeBody } from './cardBodies'
import { PLAY_METHOD_ABOUT } from './deliveryModel'
import { Card, Kpis, Pair, TabBody, type TabProps } from './InsightsParts'
import {
  BUCKET_WORD, HOURS, WEEKDAYS_SHORT, bucketNames, count, countTick, directPeak, durationTick, everyUtcDay, formatDuration, hourName, plural, shareOf, sinceHistory, utcDay, zonePlace,
} from './insightsModel'
import { momentText } from '../../dates'

type Metric = 'plays' | 'watch'
type Split = 'type' | 'method'
type PeakView = 'lines' | 'stacked' | 'total'

const METRIC_LABEL: Record<Metric, string> = { plays: 'Plays', watch: 'Watch time' }
const SPLIT_LABEL: Record<Split, string> = { type: 'By type', method: 'By method' }

const PEAK_VIEW_LABEL: Record<PeakView, string> = { lines: 'Lines', stacked: 'Stacked', total: 'Total' }

const SERIES: Record<Split, ChartSeries[]> = {
  type: [{ id: 'movies', name: 'Movies', color: CHART_COLOR.movies }, { id: 'episodes', name: 'Episodes', color: CHART_COLOR.shows }],
  method: [{ id: 'direct', name: 'Direct play', color: CHART_COLOR.direct }, { id: 'direct-stream', name: 'Direct stream', color: CHART_COLOR.directStream }, { id: 'transcode', name: 'Transcode', color: CHART_COLOR.transcode }],
}

type Bucket = InsightsPlayback['series'][number]

/** The numbers a column stacks, for the metric and the split chosen. */
function split(b: Bucket, metric: Metric, by: Split): number[] {
  if (by === 'type') return metric === 'plays' ? [b.movie_plays, b.episode_plays] : [b.movie_watch_ms, b.episode_watch_ms]
  return metric === 'plays' ? [b.direct_plays, b.direct_stream_plays, b.transcode_plays] : [b.direct_watch_ms, b.direct_stream_watch_ms, b.transcode_watch_ms]
}

const PEAK_SERIES: Record<PeakView, ChartSeries[]> = {
  lines: [{ id: 'streams', name: 'Streams', color: CHART_COLOR.total }, { id: 'transcodes', name: 'Transcodes', color: CHART_COLOR.transcode }],
  stacked: [{ id: 'direct', name: 'Not transcoded', color: CHART_COLOR.direct }, { id: 'transcodes', name: 'Transcodes', color: CHART_COLOR.transcode }],
  total: [{ id: 'streams', name: 'Streams', color: CHART_COLOR.total }],
}

/** The 7 by 24 grid: which hours of the week plays start in. Only every sixth hour is labelled over the grid. */
const HOUR_MARKS = [0, 6, 12, 18]

/** Plays and watch time: how much was watched, when, by how many people, and the server's busiest moments. */
export function PlaybackTab({ filters, all }: TabProps) {
  const query = useInsightsPlayback(filters)
  const [metric, setMetric] = useState<Metric>('plays')
  const [by, setBy] = useState<Split>('type')
  const [peakView, setPeakView] = useState<PeakView>('lines')
  return (
    <TabBody query={query} what="the playback figures" all={all}>
      {(data) => {
        const { summary, range } = data
        const names = bucketNames(range)
        const buckets = sinceHistory(data.series, (b) => b.start, range, all)
        const format = metric === 'plays' ? count : formatDuration
        const peaks = everyUtcDay(data.peaks)
        const columns: Column[] = buckets.map((b) => ({ key: b.start, label: names.short(b.start), long: names.long(b.start), values: split(b, metric, by) }))
        return (
          <>
            <Kpis about="A play is a viewing of a movie or an episode that finished or lasted at least 30 seconds. Watch time is how far the picture moved forward.">
              <Tile label="Plays" value={count(summary.plays)} note={`${plural(summary.movie_plays, 'movie', 'movies')} · ${plural(summary.episode_plays, 'episode', 'episodes')}`} />
              <Tile label="Watch time" value={formatDuration(summary.watch_ms)} />
              <Tile label="Completion rate" value={shareOf(summary.completed, summary.plays)} note={`${count(summary.completed)} of ${plural(summary.plays, 'play', 'plays')} finished`} />
              <Tile
                label="Peak streams"
                value={count(summary.peak_streams)}
                note={summary.peak_at ? `On ${momentText(summary.peak_at)}` : 'No peak recorded in this range'}
              />
            </Kpis>
            <Card
              title="Plays over time"
              about={`Plays or watch time per ${BUCKET_WORD[range.bucket].toLowerCase()}, split into movies and episodes, or into direct play, direct stream and transcode. ${PLAY_METHOD_ABOUT}`}
              actions={
                <>
                  <Segmented label="Measure" options={['plays', 'watch']} labels={METRIC_LABEL} value={metric} onChange={(v) => setMetric(v as Metric)} />
                  <Segmented label="Split" options={['type', 'method']} labels={SPLIT_LABEL} value={by} onChange={(v) => setBy(v as Split)} />
                </>
              }
            >
              <ColumnChart
                label={`${METRIC_LABEL[metric]} per ${BUCKET_WORD[range.bucket].toLowerCase()}, ${by === 'type' ? 'movies and episodes' : 'direct play, direct stream and transcode'}`}
                category={BUCKET_WORD[range.bucket]}
                series={SERIES[by]}
                columns={columns}
                format={format}
                tick={metric === 'plays' ? countTick : durationTick}
                ticks={metric === 'watch' ? durationTicks : undefined}
                empty="Nobody played anything in this range."
              />
            </Card>
            <Pair>
              <Card title="When people watch" about={`Plays by the hour of the week they started, in the ${zonePlace(range.tz)} time zone. A brighter cell had more plays.`}>
                <Heatmap
                  label="Plays by hour of the week"
                  rows={[...WEEKDAYS_SHORT]}
                  columns={HOURS}
                  marks={HOUR_MARKS}
                  values={data.hours}
                  cellName={hourName}
                  format={count}
                  valueName="Plays"
                  empty="No plays started in this range."
                />
              </Card>
              <Card
                title="Peak streams"
                about="The most streams open at once on each day (UTC), and how many of them transcoded. Lines draw streams and transcodes; Stacked splits each day's peak into not transcoded and transcodes; Total draws the peak alone. This counts the whole server: the library and user filters do not apply."
                actions={<Segmented label="View" options={['lines', 'stacked', 'total']} labels={PEAK_VIEW_LABEL} value={peakView} onChange={(v) => setPeakView(v as PeakView)} />}
              >
                {peakView === 'stacked' ? (
                  <ColumnChart
                    label="Most streams open at once per day, not transcoded and transcoded, whole server"
                    category="Day"
                    series={PEAK_SERIES.stacked}
                    columns={peaks.map(({ day, record }) => ({ key: day, label: utcDay.short(day), long: utcDay.long(day), values: record && [directPeak(record), record.peak_transcodes] }))}
                    format={count}
                    tick={countTick}
                    empty="The server recorded no streams in this range."
                  />
                ) : (
                  <LineChart
                    label={peakView === 'lines' ? 'Most streams and transcodes open at once per day, whole server' : 'Most streams open at once per day, whole server'}
                    category="Day"
                    series={PEAK_SERIES[peakView]}
                    points={peaks.map(({ day, record }) => ({
                      key: day,
                      label: utcDay.short(day),
                      long: utcDay.long(day),
                      values: record && (peakView === 'lines' ? [record.peak_streams, record.peak_transcodes] : [record.peak_streams]),
                    }))}
                    format={count}
                    tick={countTick}
                    empty="The server recorded no streams in this range."
                  />
                )}
              </Card>
            </Pair>
            <Card title="Viewing time" about={CARD_ABOUT['viewing-time'](range.tz)} pin="viewing-time">
              <ViewingTimeBody data={data} />
            </Card>
            <Card title="Active people" about={`How many different people played something each ${BUCKET_WORD[range.bucket].toLowerCase()}.`}>
              <LineChart
                label={`People who played something per ${BUCKET_WORD[range.bucket].toLowerCase()}`}
                category={BUCKET_WORD[range.bucket]}
                series={[{ id: 'people', name: 'People', color: 'accent' }]}
                points={buckets.map((b) => ({ key: b.start, label: names.short(b.start), long: names.long(b.start), values: [b.people] }))}
                format={count}
                tick={countTick}
                empty="Nobody played anything in this range."
              />
            </Card>
          </>
        )
      }}
    </TabBody>
  )
}
