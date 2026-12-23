import { useEffect, useMemo, useState } from 'react'
import { Avatar, Pill, Tile, TextInput, useNow } from '@kow/shared'
import { useInsightsPeople, type InsightsPeopleSort } from '../../api/queries/insights'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { Pagination } from '../../components/Pagination'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { when } from '../librariesModel'
import { useOpenPerson } from './detailContext'
import { Card, CardEmpty, Kpis, TabBody, TitleLink, type TabProps } from './InsightsParts'
import { count, formatDuration, formatShare, plural } from './insightsModel'
import {
  COLUMN_OF_SORT, PEOPLE_SEARCH_MAX, SORT_OF_COLUMN, pagesOf, peopleParams, sortDirection, type PeopleColumnId, type Person,
} from './peopleModel'

const TABLE_STORE = localStorageTablePrefs('kow.admin.insights.people.table')

/** The view of the list, kept in the address by the page: the name to find, the order and the page (1-based). */
export interface PeopleView {
  q: string
  sort: InsightsPeopleSort
  page: number
  onQ: (q: string) => void
  onSort: (sort: InsightsPeopleSort) => void
  onPage: (page: number) => void
}

/** How long the search waits after the last key before it asks moss. */
const SEARCH_DELAY_MS = 300

/** Who watched in the range: one row per person, most watch time first. moss searches, sorts and pages the list: each
    change of the search, the order or the page asks again, and the address holds all three. */
export function PeopleTab({ filters, all, view }: TabProps & { view: PeopleView }) {
  const { q, sort, page, onQ, onSort, onPage } = view
  const query = useInsightsPeople(filters, peopleParams(q, sort, page))
  const openPerson = useOpenPerson()
  const now = useNow()
  const prefs = useTablePrefs(TABLE_STORE, [])
  // The box shows what was typed; the address (and so the call) follows it after a short pause.
  const [text, setText] = useState(q)
  // An address that changes by itself (Back, a shared link) replaces the box; the page's own echo of the typing does not.
  const [seenQ, setSeenQ] = useState(q)
  if (q !== seenQ) {
    setSeenQ(q)
    if (text.trim() !== q.trim()) setText(q)
  }
  useEffect(() => {
    if (text.trim() === q.trim()) return
    const timer = setTimeout(() => onQ(text.trim()), SEARCH_DELAY_MS)
    return () => clearTimeout(timer)
  }, [text, q, onQ])
  // A page past the end (the list got shorter): go to the last one.
  const data = query.data
  const last = data ? pagesOf(data.total) : null
  useEffect(() => {
    if (last !== null && page > last && !query.isPlaceholderData) onPage(last)
  }, [last, page, onPage, query.isPlaceholderData])

  const columns = useMemo<DataTableColumn<Person, PeopleColumnId>[]>(() => [
    {
      id: 'name', header: 'Person', hideable: false, label: false, minWidth: 180, sortValue: (u) => u.name,
      render: (u) => (
        <span className="ins-person-cell">
          <Avatar name={u.name} />
          <span className="ins-person-name">{u.name}</span>
          {u.live && <Pill tone="positive">Live</Pill>}
        </span>
      ),
    },
    { id: 'plays', header: 'Plays', numeric: true, defaultWidth: 90, sortValue: (u) => u.plays, render: (u) => count(u.plays) },
    { id: 'watch', header: 'Watch time', numeric: true, defaultWidth: 120, sortValue: (u) => u.watch_ms, render: (u) => formatDuration(u.watch_ms) },
    {
      id: 'direct', header: 'Not transcoded', numeric: true, defaultWidth: 110,
      headerTitle: 'The share of this person\'s plays sent as the file is, without a transcode', render: (u) => formatShare(u.direct_pct / 100),
    },
    {
      id: 'finished', header: 'Finished', numeric: true, defaultWidth: 100,
      headerTitle: 'The share of this person\'s plays that were watched to the end', render: (u) => formatShare(u.completed_pct / 100),
    },
    { id: 'top', header: 'Watched most', defaultWidth: 220, render: (u) => (u.top_title ? <TitleLink title={u.top_title} /> : '—') },
    {
      id: 'seen', header: 'Last seen', numeric: true, defaultWidth: 150, cellClassName: 'dim', sortValue: (u) => u.last_seen_at,
      render: (u) => <time dateTime={u.last_seen_at}>{when(u.last_seen_at, now)}</time>,
    },
  ], [now])

  return (
    <TabBody query={query} what="the people figures" all={all}>
      {({ summary, users, total }) => {
        const searching = q.trim() !== ''
        const pages = pagesOf(total)
        const at = Math.min(page, pages)
        return (
          <>
            <Kpis about="People who played something in this range.">
              <Tile label="Active people" value={count(summary.active_users)} />
              <Tile label="Plays" value={count(summary.plays)} />
              <Tile label="Watch time" value={formatDuration(summary.watch_ms)} />
            </Kpis>
            <Card
              title="People"
              about="Each person's plays and watch time. Click a person for their figures. Click Person, Plays, Watch time or Last seen to sort by it: names go A to Z, the others most first. Not transcoded is the share of plays with the video sent as it is. Live means the person is watching now."
              actions={
                <TextInput
                  type="search"
                  aria-label="Search people by name"
                  placeholder="Search by name"
                  maxLength={PEOPLE_SEARCH_MAX}
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                />
              }
            >
              {total === 0 ? (
                <CardEmpty>{searching ? `No person's name contains "${q.trim()}".` : 'Nobody played anything in this range.'}</CardEmpty>
              ) : (
                <>
                  <p className="ins-count" role="status">
                    {searching ? `${plural(total, 'person', 'people')} match "${q.trim()}"` : plural(total, 'person', 'people')}
                  </p>
                  <DataTable
                    className="ins-table ins-people dt-flat"
                    label="People by plays and watch time"
                    rows={users}
                    columns={columns}
                    rowKey={(u) => u.id}
                    sort={{ id: COLUMN_OF_SORT[sort], dir: sortDirection(sort) }}
                    sortedByServer
                    onSortChange={(next) => {
                      const chosen = SORT_OF_COLUMN[next.id]
                      if (chosen && chosen !== sort) onSort(chosen)
                    }}
                    prefs={prefs}
                    plainClickOpens={!!openPerson}
                    onRowOpen={openPerson}
                  />
                  <Pagination
                    label="People pages"
                    page={at}
                    pages={pages}
                    busy={query.isPlaceholderData}
                    onPage={onPage}
                  />
                </>
              )}
            </Card>
          </>
        )
      }}
    </TabBody>
  )
}
