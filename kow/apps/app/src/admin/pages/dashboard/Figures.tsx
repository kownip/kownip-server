/* The Small widgets of one figure each: what the server does now, what it holds, and how it is. The ones that read the
   dashboard's own answer ask for nothing else; two of the same figure's data share one query. */
import type { ReactNode } from 'react'
import { useNow } from '@kow/shared'
import { useInsightsPeople } from '../../api/queries/insights'
import type { Dashboard as DashboardData } from '../../api/queries/jobs'
import type { Library } from '../../api/queries/libraries'
import { useLoadedMetrics, useMetrics } from '../../api/queries/metrics'
import { Meter, Sparkline } from '../../components/charts'
import { plural } from '../insights/insightsModel'
import { METADATA_SETTINGS } from '../../components/navItems'
import { widgetDef, type FigureId } from './catalog'
import { sum, uptime, type Attention } from './model'
import { egressNow, egressShape, formatRate, streamShape } from './series'
import { Figure, QueryFigure } from './Widget'
import { browserZone } from '../../dates'
import { formatBytes } from '../../../bytes'

export interface FigureProps { data: DashboardData; attention: Attention[] }

/** The title and the icon of a figure, as the gallery has them. */
const headOf = (id: FigureId) => {
  const { name, icon: Icon } = widgetDef(id)
  return { title: name, icon: <Icon /> }
}

/** The last 24 hours, while a chart on the page has read them anyway: a figure does not ask for them by itself. */
const useDay = (now: Date) => useLoadedMetrics('24h', '1m', now.getTime())

function Streams({ data: { streams } }: FigureProps) {
  const now = useNow(60_000)
  const day = useDay(now)
  return (
    <Figure
      {...headOf('streams')} to="/insights"
      value={streams ? streams.active.toLocaleString() : '—'}
      note={!streams ? 'Could not be read.' : streams.active === 0 ? 'Nobody is watching.' : `${streams.transcodes.toLocaleString()} transcoding`}
      chart={streams && day && <Sparkline values={streamShape(day, 60, now)} title="The last 24 hours" />}
    />
  )
}

function EgressNow() {
  const now = useNow(60_000)
  const day = useDay(now)
  return (
    <QueryFigure {...headOf('egress-now')} query={useMetrics('1m', '10s')} what="the send speed" to="/insights?tab=bandwidth">
      {(history) => {
        const speed = egressNow(history)
        return speed === undefined
          ? { value: '—', note: 'Not measured now.' }
          : { value: formatRate(speed), note: 'sent to players', chart: day && <Sparkline values={egressShape(day, 15, now)} title="The last 24 hours" /> }
      }}
    </QueryFigure>
  )
}

function People() {
  const now = useNow(60_000)
  // Cut at the quarter hour, so the query keeps its key while the minutes pass.
  const quarter = Math.floor(now.getTime() / 900_000) * 900_000
  const query = useInsightsPeople({ from: new Date(quarter - 864e5).toISOString(), tz: browserZone() })
  return (
    <QueryFigure {...headOf('people')} query={query} what="the history" to="/insights?tab=people">
      {({ summary }) => ({ value: summary.active_users.toLocaleString(), note: 'watched, last 24 h' })}
    </QueryFigure>
  )
}

/** How many titles the libraries of one kind hold, and their files. */
function Titles({ id, data, kind, count, files }: { id: FigureId; data: DashboardData; kind: Library['kind']; count: 'movies' | 'series'; files: [string, string] }) {
  const counts = data.library_counts?.filter((c) => data.libraries?.find((l) => l.id === c.library_id)?.kind === kind)
  return (
    <Figure
      {...headOf(id)} to="/library"
      value={counts ? sum(counts, count).toLocaleString() : '—'}
      note={counts ? plural(sum(counts, 'files'), ...files) : 'Could not be counted.'}
    />
  )
}

function Storage({ data: { library_counts: counts } }: FigureProps) {
  return (
    <Figure
      {...headOf('storage')} to="/library"
      value={counts ? formatBytes(sum(counts, 'size_bytes')) : '—'}
      note={counts ? `in ${plural(sum(counts, 'files'), 'file', 'files')}` : 'Could not be counted.'}
    />
  )
}

function Disk({ data }: FigureProps) {
  const disk = data.resources?.data_dir
  const used = disk && disk.total_bytes - disk.free_bytes
  return (
    <Figure
      {...headOf('disk')}
      value={disk ? formatBytes(disk.free_bytes) : '—'}
      note={disk ? `of ${formatBytes(disk.total_bytes)}` : 'Could not be read.'}
      chart={disk && used !== undefined && disk.total_bytes > 0 && (
        <Meter label="Data disk in use" value={used} max={disk.total_bytes} text={`${formatBytes(used)} of ${formatBytes(disk.total_bytes)} in use`} />
      )}
    />
  )
}

function Problems({ attention }: FigureProps) {
  const errors = attention.filter((a) => a.tone === 'negative').length
  const warnings = attention.length - errors
  return (
    <Figure
      {...headOf('problems')}
      value={attention.length.toLocaleString()}
      tone={errors > 0 ? 'negative' : warnings === 0 ? 'positive' : undefined}
      note={attention.length === 0 ? 'Nothing needs you.' : `${plural(errors, 'error', 'errors')} · ${plural(warnings, 'warning', 'warnings')}`}
    />
  )
}

/** Only the providers that the chosen metadata server uses: another one needs no key. */
function Providers({ data: { metadata_providers } }: FigureProps) {
  const providers = metadata_providers?.filter((p) => p.in_use)
  return (
    <Figure
      {...headOf('providers')} to={METADATA_SETTINGS}
      value={providers ? `${providers.filter((p) => p.configured).length.toLocaleString()} of ${providers.length.toLocaleString()}` : '—'}
      note={!providers ? 'Could not be read.' : providers.length === 0 ? 'none in use' : 'configured'}
    />
  )
}

function Database({ data }: FigureProps) {
  const ok = data.health.status === 'ok'
  return <Figure {...headOf('database')} tone={ok ? 'positive' : 'negative'} text={!ok} value={ok ? 'OK' : 'Not answering'} note={ok ? 'It answers.' : 'kownip cannot read it.'} />
}

export const FIGURES: Record<FigureId, (props: FigureProps) => ReactNode> = {
  streams: Streams,
  'egress-now': EgressNow,
  people: People,
  problems: Problems,
  movies: ({ data }) => <Titles id="movies" data={data} kind="movies" count="movies" files={['file', 'files']} />,
  shows: ({ data }) => <Titles id="shows" data={data} kind="shows" count="series" files={['episode file', 'episode files']} />,
  storage: Storage,
  disk: Disk,
  uptime: ({ data }) => <Figure {...headOf('uptime')} value={uptime(data.server.uptime_s)} note="since the last start" />,
  database: Database,
  providers: Providers,
  version: ({ data: { server } }) => <Figure {...headOf('version')} value={<span className="dash-mono">{server.version}</span>} text={server.version.length > 8} note={`API spec ${server.spec_version}`} />,
}
