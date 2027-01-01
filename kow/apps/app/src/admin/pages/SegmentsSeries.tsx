// One series' segments: every episode file by season, a bar each, "Detect now" per series and season, and whether
// detection reads the series.
import { useParams } from 'react-router'
import { ApiError, ErrorPanel, Segmented, useErrorToast } from '@kow/shared'
import { useSegmentScope, useSegmentSeries, useSeriesInfo, useSetSeriesScope } from '../../queries/segments'
import { SEGMENTS_PATH } from '../components/navItems'
import { Crumb } from '../components/Crumb'
import { Link } from '../router'
import { RULE_LABEL, filePath, groupBySeason, includeOf, ruleOf, type SeriesRule } from './segmentsModel'
import { DetectNow, DetectionOffNote, KindChips, KindLegend, Timeline, useDetectionOn } from './SegmentsParts'
import '../components/ListPage.css'
import './JobPage.css'
import './Segments.css'

export function SegmentsSeries() {
  const id = useParams().id ?? ''
  const series = useSegmentSeries(id)
  const info = useSeriesInfo(id)
  const on = useDetectionOn()
  const title = info.data?.title ?? 'Series'
  const groups = series.data ? groupBySeason(series.data.episodes, info.data?.seasons ?? []) : []
  const notFound = series.error instanceof ApiError && series.error.status === 404

  return (
    <div className="list-page job-page seg-page">
      <div className="kow-page-title">
        <div className="title-stack">
          <Crumb to={SEGMENTS_PATH}>Segments</Crumb>
          <h1>{title}</h1>
        </div>
        <div className="kow-page-actions">
          <DetectNow target={{ kind: 'series', id }} name={title} />
        </div>
      </div>
      {on === false && <DetectionOffNote />}
      <SeriesRuleRow id={id} title={title} />
      {notFound ? (
        <p className="empty"><span>There is no series with this id.</span><Link className="btn" to={SEGMENTS_PATH}>Back to Segments</Link></p>
      ) : series.isError ? (
        <ErrorPanel error={series.error} title="Couldn't load the episodes" onRetry={() => void series.refetch()} />
      ) : !series.data ? (
        <p className="drawer-note" role="status">Loading…</p>
      ) : groups.length === 0 ? (
        <p className="empty">No episode file has a known length yet. kownip reads it at the next scan.</p>
      ) : (
        <>
          <KindLegend />
          {groups.map((g) => (
            <section key={g.seasonId} className="seg-season" aria-label={g.title}>
              <div className="seg-season-head">
                <h2>{g.title}</h2>
                <DetectNow target={{ kind: 'season', id: g.seasonId }} label="Detect Season" name={g.title} />
              </div>
              <ul className="seg-episodes">
                {g.episodes.map((ep) => {
                  const label = `${g.title}, episode ${ep.episode}`
                  return (
                    <li key={ep.file_id}>
                      <Link to={filePath(ep.file_id, { series: id, label: `${title}: ${label}` })} aria-label={label}>
                        <span className="seg-ep-num">{ep.episode}</span>
                        <Timeline segments={ep.segments} durationMs={ep.duration_ms} />
                        <KindChips segments={ep.segments} locked={ep.locked_kinds} />
                      </Link>
                    </li>
                  )
                })}
              </ul>
            </section>
          ))}
        </>
      )}
    </div>
  )
}

/** Whether scheduled detection reads this series: as its library says, always, or never. */
function SeriesRuleRow({ id, title }: { id: string; title: string }) {
  const scope = useSegmentScope()
  const set = useSetSeriesScope()
  const showError = useErrorToast()
  if (!scope.data) return null
  const rule = scope.data.series.find((s) => s.series_id === id)
  return (
    <div className="seg-rule-row">
      <span>Scheduled Detection</span>
      <Segmented
        label={`${title}: scheduled detection`}
        options={['library', 'include', 'exclude']}
        labels={RULE_LABEL}
        value={ruleOf(rule?.include)}
        disabled={set.isPending}
        onChange={(v) => set.mutate({ seriesId: id, include: includeOf(v as SeriesRule) }, { onError: (err) => showError(err, "Couldn't change the series rule") })}
      />
    </div>
  )
}
