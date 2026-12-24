import { useState } from 'react'
import { Pill, Segmented, Tile } from '@kow/shared'
import { useInsightsProblems, type RefusalGroup } from '../../api/queries/insights'
import { BarList, CHART_COLOR, LineChart } from '../../components/charts'
import { Rows } from '../../components/Rows'
import { ISSUES_PATH } from '../../components/navItems'
import { Link } from '../../router'
import { endReasonText, methodText, refusalText, transcodeReasonText } from './deliveryModel'
import { Card, CardEmpty, Item, Kpis, MiniTable, Pair, TabBody, type TabProps } from './InsightsParts'
import { BUCKET_WORD, bucketNames, count, countTick, formatDuration, plural, shareOf, sinceHistory } from './insightsModel'
import { momentText } from '../../dates'

const GROUP_LABEL: Record<RefusalGroup, string> = { reason: 'Reason', client: 'Client', user: 'Person' }

/** What went wrong: the issues people reported, the playback starts that were refused, the sessions that never got a
    picture, how sessions ended, and what players reported about themselves. */
export function ProblemsTab({ filters, all }: TabProps) {
  const [group, setGroup] = useState<RefusalGroup>('reason')
  const query = useInsightsProblems({ ...filters, group_by: group })
  return (
    <TabBody query={query} what="the problem figures" all={all}>
      {(data) => {
        const { summary, range } = data
        const names = bucketNames(range)
        const per = BUCKET_WORD[range.bucket].toLowerCase()
        const buckets = sinceHistory(data.series, (b) => b.start, range, all)
        return (
          <>
            <Kpis about="An issue is an error a person sent from the app. A failed start is a playback session that ended before the server sent any media, so the player never showed a picture. A refused start is a request to play that the server turned down with a reason, so no session began.">
              <Tile label="Issues reported" value={count(summary.reported)} />
              <Tile label="Open issues" value={count(summary.open)} note="Of the issues reported in this range" />
              <Tile
                label="Failed starts"
                value={count(summary.failed_starts)}
                note={`${shareOf(summary.failed_starts, summary.sessions)} of ${plural(summary.sessions, 'session', 'sessions')}`}
              />
              <Tile label="Refused starts" value={count(summary.refused_starts)} note="Requests to play that the server turned down" />
            </Kpis>
            <Card title="Over time" about={`Issues reported and failed starts per ${per}. Reported issues do not follow the library filter.`}>
              <LineChart
                label={`Issues reported and failed starts per ${per}`}
                category={BUCKET_WORD[range.bucket]}
                series={[{ id: 'reported', name: 'Issues reported', color: CHART_COLOR.reported }, { id: 'failed', name: 'Failed starts', color: CHART_COLOR.failed }]}
                points={buckets.map((b) => ({ key: b.start, label: names.short(b.start), long: names.long(b.start), values: [b.reported, b.failed_starts] }))}
                format={count}
                tick={countTick}
                empty="No issue was reported and no playback failed to start in this range."
              />
            </Card>
            <Pair>
              <Card title="How sessions ended" about="Why each closed session ended, most first. A session still open is not counted.">
                <BarList
                  label="Sessions by the reason they ended"
                  ordered
                  items={data.end_reasons.map((r) => ({ key: r.name, name: endReasonText(r.name), value: r.count, display: plural(r.count, 'session', 'sessions') }))}
                  empty="No session ended in this range."
                />
              </Card>
              <Card title="Why streams transcoded" about="The reason the server re-encoded the video, most sessions first.">
                <BarList
                  label="Transcoded sessions by reason"
                  ordered
                  items={data.transcode_reasons.map((r) => ({ key: r.name, name: transcodeReasonText(r.name), value: r.count, display: plural(r.count, 'session', 'sessions') }))}
                  empty="No session transcoded in this range."
                />
              </Card>
            </Pair>
            <Card
              title="Refused starts"
              about="Requests to play that the server turned down with a reason, counted by the group you choose, most first. This list follows the person filter, not the library filter."
              actions={<Segmented label="Group by" options={['reason', 'client', 'user']} labels={GROUP_LABEL} value={group} onChange={(v) => setGroup(v as RefusalGroup)} />}
            >
              {data.refusals.groups.length === 0 ? (
                <CardEmpty>The server refused no playback start in this range.</CardEmpty>
              ) : (
                <MiniTable
                  label={`Refused starts by ${GROUP_LABEL[data.refusals.group_by].toLowerCase()}`}
                  heads={[GROUP_LABEL[data.refusals.group_by], 'Refused starts', 'Last refused']}
                  rows={data.refusals.groups.map((g) => ({
                    key: g.name,
                    cells: [
                      data.refusals.group_by === 'reason' ? refusalText(g.name) : g.name,
                      count(g.count),
                      <time key="t" dateTime={g.last_refused_at}>{momentText(g.last_refused_at)}</time>,
                    ],
                  }))}
                />
              )}
              {data.refusals.recent.length > 0 && (
                <Rows label="Recent refused starts">
                  {data.refusals.recent.map((r) => (
                    <Item
                      key={`${r.refused_at}-${r.user}-${r.title}`}
                      name={r.title}
                      desc={`${r.user} · ${r.client_name || 'Unknown client'}`}
                      meta={<time dateTime={r.refused_at}>{momentText(r.refused_at)}</time>}
                      end={<span className="ins-muted">{refusalText(r.reason)}</span>}
                    />
                  ))}
                </Rows>
              )}
            </Card>
            <Card
              title="Player reports"
              about="What players said about their own sessions: whether a picture appeared, how long it took, the errors they hit and how often playback stalled. A session has one report; a newer one replaces the older. This list follows the person filter, not the library filter."
            >
              <div className="ins-kpis" data-count={4}>
                <Tile label="Reports received" value={count(data.player_reports.reports)} />
                <Tile label="Never showed a picture" value={count(data.player_reports.without_first_frame)} />
                <Tile
                  label="Time to first picture"
                  value={data.player_reports.median_first_frame_ms === null ? 'None reported' : `${count(data.player_reports.median_first_frame_ms)} ms`}
                  note="Median of the reports that gave one"
                />
                <Tile
                  label="Stalls"
                  value={count(data.player_reports.stalls)}
                  note={`${formatDuration(data.player_reports.stalled_ms)} stalled in total`}
                />
              </div>
              <BarList
                label="Player reports by error code"
                ordered
                items={data.player_reports.errors.map((e) => ({ key: e.name, name: <span className="ins-mono">{e.name}</span>, value: e.count, display: plural(e.count, 'report', 'reports') }))}
                empty="No player reported an error in this range."
              />
              {data.player_reports.recent.length > 0 && (
                <Rows label="Recent player reports">
                  {data.player_reports.recent.map((r) => (
                    <Item
                      key={r.session_id}
                      name={r.error_code ? <span className="ins-mono">{r.error_code}</span> : 'No error'}
                      desc={`${r.user} · ${r.client_name}${r.error_message ? ` · ${r.error_message}` : ''}`}
                      details={`${r.first_frame_ms === null ? 'No picture' : `${count(r.first_frame_ms)} ms to the first picture`} · ${plural(r.stall_count, 'stall', 'stalls')} · ${formatDuration(r.played_ms)} played`}
                      meta={<time dateTime={r.reported_at}>{momentText(r.reported_at)}</time>}
                      end={<Pill tone={r.first_frame ? 'neutral' : 'warning'}>{r.first_frame ? 'Showed a picture' : 'No picture'}</Pill>}
                    />
                  ))}
                </Rows>
              )}
            </Card>
            <Card title="Issues by code" about="Reported issues per error code, most first.">
              <BarList
                label="Reported issues by error code"
                ordered
                items={data.codes.map((c) => ({ key: c.name, name: <span className="ins-mono">{c.name}</span>, value: c.count, display: `${count(c.count)} ${c.count === 1 ? 'issue' : 'issues'}` }))}
                empty="Nobody reported an issue in this range."
              />
            </Card>
            <Card
              title="Recent issues"
              about="The 10 newest issues reported in this range. Open the Issues page to read a report and resolve it."
              actions={data.recent.length > 0 ? <Link className="ins-more" to={ISSUES_PATH}>All issues</Link> : undefined}
            >
              {data.recent.length === 0 ? (
                <CardEmpty>Nobody reported an issue in this range.</CardEmpty>
              ) : (
                <Rows label="Recent issues">
                  {data.recent.map((i) => (
                    <Item
                      key={i.id}
                      name={<Link className="ins-link" to={ISSUES_PATH}>{i.title}</Link>}
                      desc={<><span className="ins-mono">{i.code}</span> · sent by {i.reporter}</>}
                      meta={<time dateTime={i.created_at}>{momentText(i.created_at)}</time>}
                      end={<Pill tone={i.status === 'open' ? 'warning' : 'positive'}>{i.status === 'open' ? 'Open' : 'Resolved'}</Pill>}
                    />
                  ))}
                </Rows>
              )}
            </Card>
            <Card title="Recent failed starts" about="The 10 newest playback sessions in this range that ended before the server sent any media.">
              {data.failed_starts.length === 0 ? (
                <CardEmpty>Every playback in this range started.</CardEmpty>
              ) : (
                <Rows label="Recent failed starts">
                  {data.failed_starts.map((f) => (
                    <Item
                      key={`${f.started_at}-${f.user}-${f.title}`}
                      name={f.title}
                      desc={`${f.user} · ${f.client_name}`}
                      meta={<time dateTime={f.started_at}>{momentText(f.started_at)}</time>}
                      end={<Pill>{methodText(f.play_method)}</Pill>}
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
