import { Drawer, Pill, Tile, usePhoneLayout, useNow } from '@kow/shared'
import { useInsightsPerson, type InsightsFilters } from '../../api/queries/insights'
import { BarList } from '../../components/charts'
import { Link } from '../../router'
import { when } from '../librariesModel'
import { PlaysOverTime, rangeText } from './DetailParts'
import { Card, Kpis, TabBody, TitleLink } from './InsightsParts'
import { CLIENT_UNKNOWN } from './historyModel'
import { userPath } from '../user/userTabs'
import { count, formatDuration, formatShare, plural } from './insightsModel'

/** One person over the range: their figures, plays over time, the titles they watched most and the clients they used.
    The Library filter of the page applies; the User filter does not, because the sheet names the person. */
export function PersonSheet({ userId, filters, all, historyTo, onClose }: {
  userId: string
  filters: InsightsFilters
  all: boolean
  /** The History address with the same range, narrowed to this person. */
  historyTo: string
  onClose: () => void
}) {
  const query = useInsightsPerson(userId, filters)
  const phone = usePhoneLayout()
  const now = useNow()
  const name = query.data?.user.name ?? 'Person'
  return (
    <Drawer
      addressed
      variant={phone ? 'bottom' : 'side'}
      title={name}
      description={query.data ? `Person · ${rangeText(query.data.range)}` : 'Person · Loading their figures'}
      onClose={onClose}
    >
      <div className="ins-sheet">
        <div className="ins-sheet-actions">
          <Link className="btn" to={userPath(userId)}>Account</Link>
          <Link className="btn" to={historyTo}>Play history</Link>
          {query.data?.user.live && <Pill tone="positive">Watching now</Pill>}
        </div>
        <TabBody query={query} what="this person's figures" all={all}>
          {({ user, summary, series, top_titles, clients, range }) => (
            <>
              <Kpis about={summary.last_seen_at ? `Last seen ${when(summary.last_seen_at, now)}. A play is a viewing that finished or lasted at least 30 seconds.` : 'A play is a viewing that finished or lasted at least 30 seconds.'}>
                <Tile label="Plays" value={count(summary.plays)} note={`${plural(summary.sessions, 'session', 'sessions')} · ${plural(summary.titles, 'title', 'titles')}`} />
                <Tile label="Watch time" value={formatDuration(summary.watch_ms)} />
                <Tile label="Finished" value={formatShare(summary.completed_pct / 100)} note={`${count(summary.completed)} of ${plural(summary.plays, 'play', 'plays')}`} />
                <Tile label="Not transcoded" value={formatShare(summary.direct_pct / 100)} note="The video was sent as it is" />
              </Kpis>
              <PlaysOverTime series={series} range={range} all={all} what={user.name} empty={`${user.name} played nothing in this range.`} />
              <Card title="Watched most" about="The movies and shows with the most watch time, top 10.">
                <BarList
                  label={`Titles ${user.name} watched most`}
                  ordered
                  items={top_titles.map((t) => ({
                    key: `${t.title.kind}-${t.title.id}`,
                    name: <TitleLink title={t.title} />,
                    detail: `${plural(t.plays, 'play', 'plays')} · ${formatShare(t.plays > 0 ? t.completed / t.plays : 0)} finished`,
                    value: t.watch_ms,
                    display: formatDuration(t.watch_ms),
                  }))}
                  empty={`${user.name} played no movie or show in this range.`}
                />
              </Card>
              <Card title="Clients used" about="The apps and devices their sessions came from, most sessions first, up to 20.">
                <BarList
                  label={`Clients ${user.name} used`}
                  items={clients.map((c) => ({
                    key: c.name || CLIENT_UNKNOWN,
                    name: c.name || CLIENT_UNKNOWN,
                    detail: `${formatShare(c.direct_pct / 100)} not transcoded`,
                    value: c.sessions,
                    display: plural(c.sessions, 'session', 'sessions'),
                  }))}
                  empty={`${user.name} had no session in this range.`}
                />
              </Card>
            </>
          )}
        </TabBody>
      </div>
    </Drawer>
  )
}
