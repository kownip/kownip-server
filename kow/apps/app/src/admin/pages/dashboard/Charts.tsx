import { useMemo, type ReactNode } from 'react'
import { useNow } from '@kow/shared'
import { useInsightsBandwidth, useInsightsPeople, useInsightsPlayback, useInsightsTitles, type InsightsTitles } from '../../api/queries/insights'
import { useMetrics, type MetricsHistory } from '../../api/queries/metrics'
import { BarList, CHART_COLOR, ColumnChart, LineChart, type BarItem, type ChartSeries } from '../../components/charts'
import { PresetGroup } from '../../components/PresetGroup'
import { TitleLink } from '../insights/InsightsParts'
import type { WidgetSize } from './catalog'
import {
  BUCKET_WORD, bucketNames, count, countTick, everyUtcDay, filtersOf, formatDuration, plural, utcDay, type RangeId,
} from '../insights/insightsModel'
import {
  LIVE_LABEL, LIVE_RANGES, LIVE_TITLE, RANK_LABEL, RANK_RANGES, RANK_SENTENCE, RANK_TITLE, egressOf, formatMbps, formatRate, megabits,
  meanBytesPerS, peakStreams, slotLabel, slotName, slotsOf, streamShape, type LiveRange, type RankRange,
} from './series'
import { QueryBody, Widget } from './Widget'
import { browserZone } from '../../dates'
import { formatBytes } from '../../../bytes'

/** What the widgets with a range get: the size of their cell, the range saved with them, and how to change it. */
export interface RangeProps { size: WidgetSize; range: string | undefined; onRange: (range: string) => void }

const liveRange = (range: string | undefined): LiveRange => LIVE_RANGES.find((r) => r === range) ?? '24h'
const rankRange = (range: string | undefined): RankRange => RANK_RANGES.find((r) => r === range) ?? '7d'

const METHODS: ChartSeries[] = [
  { id: 'direct', name: 'Not transcoded', color: CHART_COLOR.direct },
  { id: 'transcode', name: 'Transcode', color: CHART_COLOR.transcode },
]
/** The plays of the last 7 or 30 days: the insights split them in three, so the chart has a Direct stream series. */
const PLAY_METHODS: ChartSeries[] = [
  { id: 'direct', name: 'Direct play', color: CHART_COLOR.direct },
  { id: 'direct-stream', name: 'Direct stream', color: CHART_COLOR.directStream },
  { id: 'transcode', name: 'Transcode', color: CHART_COLOR.transcode },
]

/** The range picker of a widget: its buttons are named by what the widget is. */
function LivePicker({ what, value, onChange }: { what: string; value: LiveRange; onChange: (r: LiveRange) => void }) {
  return <PresetGroup label={`${what} range`} options={LIVE_RANGES} labels={LIVE_LABEL} value={value} onChange={onChange} />
}

/** The filters of an insights call over the last `range`, cut in the browser's time zone. */
function useRangeFilters(range: RangeId) {
  const now = useNow(60_000)
  return useMemo(() => filtersOf({ range }, now, null, null, browserZone()), [range, now])
}

/** The most streams open at once in a history. */
const peakOf = (history: MetricsHistory, hour: boolean, now: Date) => Math.max(0, ...streamShape(history, hour ? 6 : 60, now))

function PlaybackLive({ range, picker }: { range: '1h' | '24h'; picker: ReactNode }) {
  const now = useNow(60_000)
  const hour = range === '1h'
  // 1 hour: samples of 10 seconds, one column a minute. 24 hours: samples of a minute, one column an hour.
  const query = useMetrics(hour ? '1h' : '24h', hour ? '10s' : '1m')
  const peak = query.data ? peakOf(query.data, hour, now) : undefined
  return (
    <Widget
      title="Playback activity" range={LIVE_TITLE[range]} keys={METHODS} to="/insights" picker={picker}
      stats={peak === undefined ? undefined : `Peak ${plural(peak, 'stream', 'streams')} open`}
    >
      <QueryBody query={query} what="the playback activity">
        {(history) => (
          <ColumnChart
            compact
            label={`Streams open at once, ${hour ? 'per minute' : 'per hour'}, not transcoded and transcoded`}
            category={hour ? 'Minute' : 'Hour'}
            series={METHODS}
            columns={slotsOf(history, hour ? 6 : 60, now).map((s) => {
              const p = peakStreams(s)
              return { key: s.start.toISOString(), label: slotLabel(s, hour), long: slotName(s), values: [p.direct, p.transcode] }
            })}
            format={count}
            tick={countTick}
            empty={`No stream was open in the ${LIVE_TITLE[range]}.`}
          />
        )}
      </QueryBody>
    </Widget>
  )
}

function PlaybackDays({ range, picker }: { range: '7d' | '30d'; picker: ReactNode }) {
  const query = useInsightsPlayback(useRangeFilters(range))
  return (
    <Widget
      title="Playback activity" range={LIVE_TITLE[range]} keys={PLAY_METHODS} to="/insights" picker={picker}
      stats={query.data ? plural(query.data.summary.plays, 'play', 'plays') : undefined}
    >
      <QueryBody query={query} what="the playback activity">
        {({ series, range: used }) => {
          const names = bucketNames(used)
          return (
            <ColumnChart
              compact
              label={`Plays per ${BUCKET_WORD[used.bucket].toLowerCase()}, direct play, direct stream and transcode`}
              category={BUCKET_WORD[used.bucket]}
              series={PLAY_METHODS}
              columns={series.map((b) => ({ key: b.start, label: names.short(b.start), long: names.long(b.start), values: [b.direct_plays, b.direct_stream_plays, b.transcode_plays] }))}
              format={count}
              tick={countTick}
              empty={`Nobody played anything in the ${LIVE_TITLE[range]}.`}
            />
          )
        }}
      </QueryBody>
    </Widget>
  )
}

/** Playback activity: the streams open at once (1h, 24h, from the metrics history) or the plays per day (7d, 30d, from
    the insights), split into not transcoded and transcoded; the plays are split in three, with direct stream. */
export function PlaybackWidget({ range: saved, onRange }: Omit<RangeProps, 'size'>) {
  const range = liveRange(saved)
  const picker = <LivePicker what="Playback activity" value={range} onChange={onRange} />
  return range === '1h' || range === '24h' ? <PlaybackLive range={range} picker={picker} /> : <PlaybackDays range={range} picker={picker} />
}

const EGRESS: ChartSeries[] = [{ id: 'egress', name: 'Egress', color: CHART_COLOR.total }]

function EgressLive({ range, picker }: { range: '1h' | '24h'; picker: ReactNode }) {
  const now = useNow(60_000)
  const hour = range === '1h'
  // 1 hour: samples of 10 seconds, one point a minute. 24 hours: samples of a minute, one point every 5 minutes.
  const query = useMetrics(hour ? '1h' : '24h', hour ? '10s' : '1m')
  const total = query.data ? egressOf(query.data) : undefined
  return (
    <Widget
      title="Egress" range={LIVE_TITLE[range]} to="/insights?tab=bandwidth" picker={picker}
      stats={total && <>Total {formatBytes(total.bytes)} <span aria-hidden="true">·</span> Peak {formatRate(total.peak)}</>}
    >
      <QueryBody query={query} what="the egress">
        {(history) => (
          <LineChart
            compact
            label="Media send speed in megabits per second"
            category={hour ? 'Minute' : '5 minutes'}
            series={EGRESS}
            points={slotsOf(history, hour ? 6 : 5, now).map((s) => ({ key: s.start.toISOString(), label: slotLabel(s, true), long: slotName(s), values: [megabits(meanBytesPerS(s))] }))}
            format={formatMbps}
            empty={`The server sent no media in the ${LIVE_TITLE[range]}.`}
          />
        )}
      </QueryBody>
    </Widget>
  )
}

function EgressDays({ range, picker }: { range: '7d' | '30d'; picker: ReactNode }) {
  const query = useInsightsBandwidth(useRangeFilters(range))
  return (
    <Widget
      title="Egress" range={LIVE_TITLE[range]} to="/insights?tab=bandwidth" picker={picker}
      stats={query.data && <>Total {formatBytes(query.data.summary.bytes)} <span aria-hidden="true">·</span> Peak {formatRate(query.data.summary.peak_bytes_per_s)}</>}
    >
      <QueryBody query={query} what="the egress">
        {({ days }) => (
          <LineChart
            compact
            label="Fastest media send speed per day in megabits per second"
            category="Day"
            series={[{ id: 'egress', name: 'Peak speed', color: CHART_COLOR.total }]}
            points={everyUtcDay(days).map(({ day, record }) => ({ key: day, label: utcDay.short(day), long: utcDay.long(day), values: record && [megabits(record.peak_bytes_per_s)] }))}
            format={formatMbps}
            empty={`The server sent no media in the ${LIVE_TITLE[range]}.`}
          />
        )}
      </QueryBody>
    </Widget>
  )
}

/** Egress: the send speed of media to players. 1h and 24h draw the metrics history; 7d and 30d draw each day's fastest
    moment from the daily record. The head says the total sent and the peak. */
export function EgressWidget({ range: saved, onRange }: Omit<RangeProps, 'size'>) {
  const range = liveRange(saved)
  const picker = <LivePicker what="Egress" value={range} onChange={onRange} />
  return range === '1h' || range === '24h' ? <EgressLive range={range} picker={picker} /> : <EgressDays range={range} picker={picker} />
}

const RANKED = 5

function RankPicker({ what, value, onChange }: { what: string; value: RankRange; onChange: (r: RankRange) => void }) {
  return <PresetGroup label={`${what} range`} options={RANK_RANGES} labels={RANK_LABEL} value={value} onChange={onChange} />
}

const topTitles = ({ movies, shows }: InsightsTitles) =>
  [...movies, ...shows].sort((a, b) => b.plays - a.plays || b.watch_ms - a.watch_ms).slice(0, RANKED)

/** Top titles: the movies and shows with the most plays, merged, from the insights. */
export function TopTitlesWidget({ size, range: saved, onRange }: RangeProps) {
  const range = rankRange(saved)
  const query = useInsightsTitles(useRangeFilters(range), 'plays')
  const to = `/insights?tab=titles&range=${range}`
  return (
    <Widget
      title="Top titles" range={RANK_TITLE[range]} to={to}
      picker={<RankPicker what="Top titles" value={range} onChange={onRange} />}
    >
      <QueryBody query={query} what="the top titles">
        {(data) => {
          const items: BarItem[] = topTitles(data).map((s) => ({
            key: `${s.title.kind}-${s.title.id}`,
            name: <TitleLink title={s.title} />,
            detail: `${formatDuration(s.watch_ms)} watched · ${plural(s.viewers, 'viewer', 'viewers')}`,
            value: s.plays,
            display: plural(s.plays, 'play', 'plays'),
          }))
          return <BarList compact={size === 'medium'} label={`Top titles by plays, ${RANK_TITLE[range]}`} ordered items={items} empty={`Nobody played a title in ${RANK_SENTENCE[range]}.`} />
        }}
      </QueryBody>
    </Widget>
  )
}

/** Most active people: who watched the most, from the insights. */
export function TopPeopleWidget({ size, range: saved, onRange }: RangeProps) {
  const range = rankRange(saved)
  const query = useInsightsPeople(useRangeFilters(range), { limit: RANKED })
  const to = `/insights?tab=people&range=${range}`
  return (
    <Widget
      title="Most active people" range={RANK_TITLE[range]} to={to}
      picker={<RankPicker what="Most active people" value={range} onChange={onRange} />}
    >
      <QueryBody query={query} what="the most active people">
        {({ users }) => (
          <BarList
            compact={size === 'medium'}
            label={`People by watch time, ${RANK_TITLE[range]}`}
            ordered
            items={users.slice(0, RANKED).map((u) => ({
              key: u.id,
              name: u.name,
              detail: u.top_title ? `Most watched: ${u.top_title.title}` : undefined,
              value: u.watch_ms,
              display: `${plural(u.plays, 'play', 'plays')} · ${formatDuration(u.watch_ms)}`,
            }))}
            empty={`Nobody played anything in ${RANK_SENTENCE[range]}.`}
          />
        )}
      </QueryBody>
    </Widget>
  )
}
