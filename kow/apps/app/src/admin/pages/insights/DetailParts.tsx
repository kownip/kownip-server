import { useState } from 'react'
import { Segmented } from '@kow/shared'
import type { InsightsRange } from '../../api/queries/insights'
import { ColumnChart, durationTicks, type Column } from '../../components/charts'
import { Card } from './InsightsParts'
import { BUCKET_WORD, bucketNames, count, countTick, durationTick, formatDuration, sinceHistory, zonePlace } from './insightsModel'
import { dateText } from '../../dates'

type Point = { start: string; plays: number; watch_ms: number }
type Metric = 'plays' | 'watch'

const METRIC_LABEL: Record<Metric, string> = { plays: 'Plays', watch: 'Watch time' }

/** The days a sheet covers, for the line under its title: "Nov 15, 2026 to Dec 14, 2026". */
export const rangeText = (range: InsightsRange) => `${dateText(range.from, range.tz)} to ${dateText(range.to, range.tz)}`

/** The card of plays (or watch time) per bucket in a sheet. `what` names whose plays they are: "this title", "Ada". */
export function PlaysOverTime({ series, range, all, what, empty }: { series: Point[]; range: InsightsRange; all: boolean; what: string; empty: string }) {
  const [metric, setMetric] = useState<Metric>('plays')
  const names = bucketNames(range)
  const buckets = sinceHistory(series, (b) => b.start, range, all)
  const unit = BUCKET_WORD[range.bucket].toLowerCase()
  const columns: Column[] = buckets.map((b) => ({
    key: b.start, label: names.short(b.start), long: names.long(b.start), values: [metric === 'plays' ? b.plays : b.watch_ms],
  }))
  return (
    <Card
      title="Plays over time"
      about={`${metric === 'plays' ? 'Plays' : 'Watch time'} of ${what} that started in each ${unit}, in the ${zonePlace(range.tz)} time zone.`}
      actions={<Segmented label="Show" options={['plays', 'watch']} labels={METRIC_LABEL} value={metric} onChange={(v) => setMetric(v as Metric)} />}
    >
      <ColumnChart
        label={`${METRIC_LABEL[metric]} of ${what} per ${unit}`}
        category={BUCKET_WORD[range.bucket]}
        series={[{ id: metric, name: METRIC_LABEL[metric], color: 'accent' }]}
        columns={columns}
        format={metric === 'plays' ? count : formatDuration}
        tick={metric === 'plays' ? countTick : durationTick}
        ticks={metric === 'watch' ? durationTicks : undefined}
        empty={empty}
      />
    </Card>
  )
}
