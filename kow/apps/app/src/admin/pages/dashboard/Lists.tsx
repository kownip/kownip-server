import { useId } from 'react'
import { Avatar, Pill, Surface, useNow } from '@kow/shared'
import { AppLink, Link, libraryPath } from '../../router'
import type { Dashboard as DashboardData } from '../../api/queries/jobs'
import { useUsers } from '../../api/queries/users'
import { ItemLink, PersonAvatarLink, PersonNameLink } from '../../components/PersonTitleLinks'
import { ProgressBar } from '../../components/ProgressBar'
import { Rows } from '../../components/Rows'
import { jobDescription, jobState, jobStateLabel } from '../jobsModel'
import { methodText } from '../insights/deliveryModel'
import { Item } from '../insights/InsightsParts'
import { plural } from '../insights/insightsModel'
import { userPath } from '../user/userTabs'
import { ago, jobName, pillClass, progressOf, sum } from './model'
import { clock, countsLine, episodeTitle, streamTitle, type Watch } from './series'
import { QueryBody, Widget } from './Widget'
import { momentText } from '../../dates'
import { formatBytes } from '../../../bytes'

/** How many rows a list shows on the dashboard; the rest is one link to its full page. */
const STREAM_ROWS = 6
const LIBRARY_ROWS = 6
const USER_ROWS = 6
const JOB_ROWS = 6
const WATCH_ROWS = 6

/** Now playing: on the page itself, not on a panel. One card per open stream, or the line that nothing plays. */
export function NowPlaying({ streams }: { streams: DashboardData['streams'] }) {
  const id = useId()
  const items = streams?.items.slice(0, STREAM_ROWS) ?? []
  const hidden = streams ? streams.active - items.length : 0
  return (
    <section className="dash-now" aria-labelledby={id}>
      <header className="dash-now-head">
        <h2 id={id}>Now playing</h2>
        <span className="dash-muted">
          {!streams
            ? 'Streams could not be read.'
            : streams.active === 0
              ? 'Nothing playing right now'
              : `${plural(streams.active, 'stream', 'streams')} open · ${streams.transcodes.toLocaleString()} transcoding`}
        </span>
        <Link className="dash-w-link" to="/insights">Insights <span aria-hidden="true">›</span></Link>
      </header>
      {streams?.active === 0 && <p className="dash-idle">Each open stream shows here, with who watches and how it is sent.</p>}
      {items.length > 0 && (
        <ul className="dash-streams" aria-label="Open streams">
          {items.map((s) => (
            <li key={s.id}>
              <Surface variant="tile" className="dash-stream">
                <span className="dash-stream-title"><ItemLink item={s.item}>{streamTitle(s.item)}</ItemLink></span>
                <span className="dash-muted"><PersonNameLink user={s.user} />{s.client ? ` · ${s.client.name}` : ''}</span>
                <span className="dash-stream-meta">
                  <Pill tone={s.idle ? 'neutral' : 'positive'}>{s.idle ? 'Idle' : methodText(s.play_method)}</Pill>
                  {s.bitrate_bps !== undefined && <span className="dash-muted dash-value">{(s.bitrate_bps / 1e6).toFixed(1)} Mbps</span>}
                </span>
                {s.position_ms !== undefined && s.duration_ms !== undefined && (
                  <ProgressBar
                    key={s.id}
                    done={s.position_ms}
                    total={s.duration_ms}
                    text={`${clock(s.position_ms)} of ${clock(s.duration_ms)}`}
                    label={`${streamTitle(s.item)} playback position`}
                    running={false}
                  />
                )}
              </Surface>
            </li>
          ))}
        </ul>
      )}
      {hidden > 0 && <p className="dash-muted dash-note">{plural(hidden, 'more stream', 'more streams')} not shown here.</p>}
    </section>
  )
}

/** Libraries: one row each with its counts, size, last scan and what is left to probe or match. */
export function LibrariesWidget({ data }: { data: DashboardData }) {
  const { libraries, library_counts: counts } = data
  const now = useNow()
  return (
    <Widget title="Libraries" to="/library" linkLabel="All libraries" stats={libraries && counts ? `${formatBytes(sum(counts, 'size_bytes'))} in ${plural(libraries.length, 'library', 'libraries')}` : undefined}>
      {!libraries ? (
        <p role="alert" className="panel-error">Libraries could not be loaded.</p>
      ) : libraries.length === 0 ? (
        <p className="chart-empty chart-empty-list">No libraries yet. <Link to="/library">Add a library</Link></p>
      ) : (
        <Rows label="Libraries">
          {libraries.slice(0, LIBRARY_ROWS).map((l) => {
            const c = counts?.find((x) => x.library_id === l.id)
            return (
              <Item
                key={l.id}
                name={<AppLink className="ins-link" to={libraryPath(l.id)}>{l.name}</AppLink>}
                desc={c ? countsLine(l.kind, c) : 'Counts unavailable'}
                meta={l.last_scan_at ? <>Last scan <time dateTime={l.last_scan_at} title={momentText(l.last_scan_at)}>{ago(l.last_scan_at, now)}</time></> : 'Never scanned'}
                end={c ? (
                  <span className="dash-pills">
                    <span className="ins-value">{formatBytes(c.size_bytes)}</span>
                    {c.unprobed > 0 && <span className="pill warning">{c.unprobed.toLocaleString()} not probed</span>}
                    {c.unmatched > 0 && <span className="pill warning">{c.unmatched.toLocaleString()} not matched</span>}
                  </span>
                ) : undefined}
              />
            )
          })}
        </Rows>
      )}
      {counts === undefined && libraries && <p role="alert" className="panel-error">Item counts could not be built.</p>}
    </Widget>
  )
}

/** Users: the accounts, the most recently seen first. */
export function UsersWidget() {
  const query = useUsers()
  const now = useNow()
  const users = query.data
  const admins = users?.filter((u) => u.is_admin).length ?? 0
  return (
    <Widget title="Users" to="/users" linkLabel="All users" stats={users ? `${plural(users.length, 'account', 'accounts')} · ${plural(admins, 'administrator', 'administrators')}` : undefined}>
      <QueryBody query={query} what="the users">
        {(all) => (all.length === 0 ? (
          <p className="chart-empty chart-empty-list">There are no users.</p>
        ) : (
          <Rows label="Users, most recently seen first">
            {[...all].sort((a, b) => (b.last_seen_at ?? '').localeCompare(a.last_seen_at ?? '')).slice(0, USER_ROWS).map((u) => (
              <Item
                key={u.id}
                className="ins-person"
                icon={<Avatar name={u.display_name || u.username} />}
                name={<Link className="ins-link" to={userPath(u.id)}>{u.display_name || u.username}</Link>}
                badge={u.disabled ? <Pill tone="warning">Disabled</Pill> : u.is_admin ? <Pill tone="neutral">Administrator</Pill> : undefined}
                meta={u.last_seen_at ? <>Last seen <time dateTime={u.last_seen_at} title={momentText(u.last_seen_at)}>{ago(u.last_seen_at, now)}</time></> : 'Never signed in'}
              />
            ))}
          </Rows>
        ))}
      </QueryBody>
    </Widget>
  )
}

function WatchItem({ w, now }: { w: Watch; now: Date }) {
  return (
    <Item
      className="ins-person"
      icon={<PersonAvatarLink user={w.user} />}
      name={<ItemLink item={w.item}>{episodeTitle(w.item)}</ItemLink>}
      desc={<><PersonNameLink user={w.user} /> · <time dateTime={w.updated_at} title={momentText(w.updated_at)}>{ago(w.updated_at, now)}</time></>}
      end={w.watched ? <span className="pill positive">Finished</span> : <span className="ins-muted ins-value">Watched to {clock(w.position_ms)}</span>}
    />
  )
}

/** Recent activity: what people watched last, and the last jobs the server ran. */
export function RecentActivityWidget({ data }: { data: DashboardData }) {
  const now = useNow()
  const watching = data.watching
  const jobs = data.jobs
  return (
    <Widget title="Recent activity" to="/jobs" linkLabel="All jobs">
      <div className="dash-recent">
        <div className="dash-recent-col">
          <h3>Recently watched</h3>
          {!watching ? (
            <p role="alert" className="panel-error">Recently watched could not be read.</p>
          ) : watching.items.length === 0 ? (
            <p className="chart-empty chart-empty-list">Nobody has watched anything yet.</p>
          ) : (
            <Rows label="Recently watched">
              {watching.items.slice(0, WATCH_ROWS).map((w) => <WatchItem key={`${w.user.id}-${w.item.id}`} w={w} now={now} />)}
            </Rows>
          )}
        </div>
        <div className="dash-recent-col">
          <h3>Recent jobs</h3>
          {!jobs ? (
            <p role="alert" className="panel-error">Jobs could not be loaded.</p>
          ) : jobs.recent.length === 0 ? (
            <p className="chart-empty chart-empty-list">No job has run yet.</p>
          ) : (
            <Rows label="Recent jobs">
              {jobs.recent.slice(0, JOB_ROWS).map((j) => {
                const p = progressOf(j)
                const what = jobDescription(j)
                return (
                  <Item
                    key={j.id}
                    name={<Link className="ins-link" to={`/jobs/${j.id}`}>{jobName(j, data.libraries)}</Link>}
                    desc={p ? undefined : what}
                    details={p ? <ProgressBar key={j.id} done={p.done} total={p.total} text={<span>{what}</span>} label={`${jobName(j, data.libraries)} progress`} /> : undefined}
                    end={<span className={pillClass(j)}>{jobStateLabel(jobState(j))}</span>}
                  />
                )
              })}
            </Rows>
          )}
        </div>
      </div>
    </Widget>
  )
}
