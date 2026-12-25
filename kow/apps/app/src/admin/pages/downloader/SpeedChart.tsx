import { LineChart, type ChartSeries } from '../../components/charts'
import { rate, speedPoints } from './downloaderModel'
import { MB } from '../../../bytes'

const SPEED: ChartSeries[] = [{ id: 'speed', name: 'Speed', color: 'accent' }]

/** What a Usenet downloader received over the last 5 minutes. The axis is in MB/s, so its ticks are
    round. `compact` is for a small box such as a Dashboard widget. */
export function SpeedChart({ history, compact }: { history: number[]; compact?: boolean }) {
  return (
    <LineChart
      label="Download speed over the last 5 minutes"
      category="Time"
      series={SPEED}
      points={speedPoints(history).map((p) => ({ key: String(p.ago), label: p.label, long: p.long, values: [p.rate / MB] }))}
      format={(mb) => rate(mb * MB)}
      compact={compact}
      empty="Nothing was downloaded in the last 5 minutes."
    />
  )
}
