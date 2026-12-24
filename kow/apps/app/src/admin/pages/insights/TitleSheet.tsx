import { Avatar, Drawer, Tile, usePhoneLayout, useNow } from '@kow/shared'
import { useInsightsTitle, type InsightsFilters, type InsightsTitleRef } from '../../api/queries/insights'
import { Rows } from '../../components/Rows'
import { AppLink, Link } from '../../router'
import { when } from '../librariesModel'
import { PersonLink } from './detailContext'
import { PlaysOverTime, rangeText } from './DetailParts'
import { Card, CardEmpty, Item, Kpis, TabBody } from './InsightsParts'
import { episodeText, reachedText } from './historyModel'
import { count, formatDuration, formatShare, plural, titleText } from './insightsModel'

/** The people the API lists for a title and the episodes it lists for a show, at most. */
const VIEWERS_LIMIT = 100
const EPISODES_LIMIT = 500

/** One movie or show over the range: its figures, plays over time, who watched and, for a show, which episodes were
    played. It is a side sheet on a wide screen and a bottom sheet on a phone. The User filter of the page narrows it to
    one person's plays. */
export function TitleSheet({ kind, id, filters, all, historyTo, onClose }: {
  kind: InsightsTitleRef['kind']
  id: string
  filters: InsightsFilters
  all: boolean
  /** The History address with the same range, narrowed to this title. */
  historyTo: string
  onClose: () => void
}) {
  const query = useInsightsTitle(kind, id, filters)
  const phone = usePhoneLayout()
  const now = useNow()
  const heading = query.data ? titleText(query.data.title) : kind === 'movie' ? 'Movie' : 'Show'
  const what = kind === 'movie' ? 'this movie' : 'this show'
  return (
    <Drawer
      addressed
      variant={phone ? 'bottom' : 'side'}
      title={heading}
      description={`${kind === 'movie' ? 'Movie' : 'Show'} · ${query.data ? rangeText(query.data.range) : 'Loading its figures'}`}
      onClose={onClose}
    >
      <div className="ins-sheet">
        <div className="ins-sheet-actions">
          <AppLink className="btn" to={`/title/${encodeURIComponent(id)}`}>Title page</AppLink>
          <Link className="btn" to={historyTo}>Play history</Link>
        </div>
        {filters.user_id && <p className="ins-note" role="note">These figures count only the plays of the person chosen in the User filter.</p>}
        <TabBody query={query} what="this title's figures" all={all}>
          {({ summary, series, viewers, episodes, range }) => (
            <>
              <Kpis about="A play is a viewing that finished or lasted at least 30 seconds. A show adds up the plays of its episodes.">
                <Tile label="Plays" value={count(summary.plays)} note={`${formatShare(summary.direct_pct / 100)} not transcoded`} />
                <Tile label="Viewers" value={count(summary.viewers)} note="Different people" />
                <Tile label="Watch time" value={formatDuration(summary.watch_ms)} />
                <Tile label="Finished" value={formatShare(summary.completed_pct / 100)} note={`${count(summary.completed)} of ${plural(summary.plays, 'play', 'plays')}`} />
              </Kpis>
              <PlaysOverTime series={series} range={range} all={all} what={what} empty={`Nobody played ${what} in this range.`} />
              <Card title="Who watched" about="The people with a play in this range, most watch time first.">
                {viewers.length === 0 ? (
                  <CardEmpty>Nobody played this title in this range.</CardEmpty>
                ) : (
                  <Rows label="People who watched this title">
                    {viewers.map((v) => (
                      <Item
                        key={v.user_id}
                        icon={<Avatar name={v.name} />}
                        name={<PersonLink userId={v.user_id}>{v.name}</PersonLink>}
                        desc={`${plural(v.plays, 'play', 'plays')} · ${formatDuration(v.watch_ms)}`}
                        details={[v.last_episode ? `Last watched ${episodeText(v.last_episode)}` : null, reachedText(v.furthest_position_ms, v.duration_ms)].filter(Boolean).join(' · ')}
                        meta={<>Last seen <time dateTime={v.last_seen_at}>{when(v.last_seen_at, now)}</time></>}
                      />
                    ))}
                  </Rows>
                )}
                {viewers.length >= VIEWERS_LIMIT && <p className="ins-about">{`moss lists at most ${VIEWERS_LIMIT} people, the ones with the most watch time.`}</p>}
              </Card>
              {kind === 'series' && (
                <Card title="Episodes played" about="The episodes with at least one play in this range, in season and episode order.">
                  {episodes.length === 0 ? (
                    <CardEmpty>Nobody played an episode of this show in this range.</CardEmpty>
                  ) : (
                    <Rows label="Episodes of this show that were played">
                      {episodes.map((e) => (
                        <Item
                          key={e.episode.id}
                          name={episodeText(e.episode)}
                          desc={`${plural(e.plays, 'play', 'plays')} · ${formatDuration(e.watch_ms)} · ${plural(e.viewers, 'viewer', 'viewers')}`}
                          end={<span className="ins-value">{`${count(e.completed)} finished`}</span>}
                        />
                      ))}
                    </Rows>
                  )}
                  {episodes.length >= EPISODES_LIMIT && <p className="ins-about">{`moss lists at most ${EPISODES_LIMIT} episodes.`}</p>}
                </Card>
              )}
            </>
          )}
        </TabBody>
      </div>
    </Drawer>
  )
}
