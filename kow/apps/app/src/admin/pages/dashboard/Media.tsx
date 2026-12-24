/* The widgets of the open requests and downloads (only with acquisition on), and the Small form of Users. */
import { DownloadIcon, RequestsIcon, UsersIcon, useNow } from '@kow/shared'
import { Link } from '../../router'
import { useDownloadQueue } from '../../api/queries/downloads'
import { PENDING_REQUESTS, useRequests } from '../../api/queries/requests'
import { useUsers } from '../../api/queries/users'
import { Rows } from '../../components/Rows'
import { DOWNLOAD_PATH, REQUESTS_PATH, grabDownloadsPath } from '../../components/navItems'
import { episodeLabel, progressPercent, queueSummary, statusTone, statusWord, targetTitle, type StatusTone } from '../acquisition/queueModel'
import { RequestTitleLink } from '../acquisition/RequestCells'
import { requestScope } from '../acquisition/requestModel'
import { Item } from '../insights/InsightsParts'
import { plural } from '../insights/insightsModel'
import type { WidgetSize } from './catalog'
import { ago } from './model'
import { QueryBody, QueryFigure, Widget } from './Widget'
import { momentText } from '../../dates'

const ROWS = 12

/** Requests waiting: what people asked for and an administrator has not answered. It shares its query with the Requests
    page's first section. */
export function RequestsWidget({ size }: { size: WidgetSize }) {
  const query = useRequests(PENDING_REQUESTS)
  const now = useNow()
  if (size === 'small') {
    return (
      <QueryFigure query={query} what="the requests" title="Requests waiting" to={REQUESTS_PATH} icon={<RequestsIcon />}>
        {({ total }) => ({ value: total.toLocaleString(), note: total === 0 ? 'Nothing to approve.' : 'for your approval' })}
      </QueryFigure>
    )
  }
  return (
    <Widget title="Requests waiting" to={REQUESTS_PATH} linkLabel="All requests" stats={query.data ? plural(query.data.total, 'request', 'requests') : undefined}>
      <QueryBody query={query} what="the requests">
        {({ items }) => (items.length === 0 ? (
          <p className="chart-empty chart-empty-list">No request waits for approval.</p>
        ) : (
          <Rows label="Requests that wait for approval, oldest first">
            {items.slice(0, ROWS).map((r) => (
              <Item
                key={r.id}
                name={<RequestTitleLink r={r} />}
                desc={[requestScope(r), r.requested_by].filter(Boolean).join(' · ')}
                end={<time className="ins-muted ins-value" dateTime={r.created_at} title={momentText(r.created_at)}>{ago(r.created_at, now)}</time>}
              />
            ))}
          </Rows>
        ))}
      </QueryBody>
    </Widget>
  )
}

const TONE_PILL: Record<StatusTone, string> = { positive: 'pill positive', warning: 'pill warning', negative: 'pill negative', muted: 'pill neutral' }

/** Downloads: the open ones, each with its state and how far it is. */
export function DownloadsWidget({ size }: { size: WidgetSize }) {
  const query = useDownloadQueue()
  if (size === 'small') {
    return (
      <QueryFigure query={query} what="the downloads" title="Downloads" to={DOWNLOAD_PATH} icon={<DownloadIcon />}>
        {({ items }) => {
          const { total, downloading, needsYou } = queueSummary(items)
          if (needsYou > 0) return { value: total.toLocaleString(), tone: 'negative', note: `${needsYou === 1 ? '1 needs' : `${needsYou.toLocaleString()} need`} you` }
          return { value: total.toLocaleString(), note: total === 0 ? 'Nothing downloads now.' : `open · ${downloading.toLocaleString()} downloading` }
        }}
      </QueryFigure>
    )
  }
  return (
    <Widget title="Downloads" to={DOWNLOAD_PATH} linkLabel="All downloads" stats={query.data ? `${query.data.items.length.toLocaleString()} open` : undefined}>
      <QueryBody query={query} what="the downloads">
        {({ items }) => (items.length === 0 ? (
          <p className="chart-empty chart-empty-list">Nothing downloads now.</p>
        ) : (
          <Rows label="Open downloads">
            {items.slice(0, ROWS).map((entry) => {
              const episode = episodeLabel(entry.target)
              const percent = progressPercent(entry)
              return (
                <Item
                  key={entry.id}
                  name={<Link className="ins-link" to={grabDownloadsPath(entry.id)}>{targetTitle(entry)}</Link>}
                  desc={episode ? [episode.main, episode.sub].filter(Boolean).join(' · ') : undefined}
                  end={<span className={TONE_PILL[statusTone(entry)]}>{statusWord(entry)}{percent !== null && ` ${percent}%`}</span>}
                />
              )
            })}
          </Rows>
        ))}
      </QueryBody>
    </Widget>
  )
}

/** Users, Small: how many accounts there are. */
export function UsersFigure() {
  const query = useUsers()
  return (
    <QueryFigure query={query} what="the users" title="Users" to="/users" icon={<UsersIcon />}>
      {(users) => ({
        value: users.length.toLocaleString(),
        note: `${users.length === 1 ? 'account' : 'accounts'} · ${plural(users.filter((u) => u.is_admin).length, 'administrator', 'administrators')}`,
      })}
    </QueryFigure>
  )
}
