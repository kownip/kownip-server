import { useMemo, useState, type ReactNode } from 'react'
import { Drawer, ErrorPanel, Pill, PlayIcon, Segmented, Tile, TextInput, usePhoneLayout, useNow } from '@kow/shared'
import { useMetricsHistory, useStreams, type MetricsHistory, type StreamSession } from '../../api/queries/liveActivity'
import { CHART_COLOR, ColumnChart, LineChart, byteTicks } from '../../components/charts'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { formatBytes, when } from '../librariesModel'
import { Card, CardEmpty, Kpis, Pair, TabSkeleton } from './InsightsParts'
import { ClientCell, Lines, PersonCell } from './SessionCells'
import { count, momentText, plural } from './insightsModel'
import {
  GROUP_LABEL, agoText, audioText, deliveryText, formatBitrate, groupSessions, outputText, playbackText, searchSessions, sessionLines, sessionTitle, summarize,
  videoText, type LiveGroup, type LiveSort, type LiveSortId,
} from './liveModel'

const TABLE_STORE = localStorageTablePrefs('kow.admin.insights.live.table')

const GROUPS: LiveGroup[] = ['none', 'user', 'title']

/** One column per thing a person asks about an open session, in the cells of the other session tables (SessionCells).
    Bitrate says Idle while idle: moss omits the rate then. The Title takes the width the others leave. */
function columns(now: Date): DataTableColumn<StreamSession, LiveSortId>[] {
  return [
    {
      id: 'user', header: 'User', hideable: false, label: false, minWidth: 120, defaultWidth: 150, sortValue: (s) => s.user.name.toLowerCase(),
      render: (s) => <PersonCell name={s.user.name} />,
    },
    {
      id: 'title', header: 'Title', minWidth: 240, sortValue: (s) => sessionTitle(s.item).toLowerCase(),
      render: (s) => { const t = sessionLines(s.item); return <Lines main={t.name} sub={t.episode} /> },
    },
    {
      id: 'playback', header: 'Playback', defaultWidth: 180, minWidth: 120, sortValue: (s) => { const p = playbackText(s); return `${p.mode} ${p.reason ?? ''}` },
      render: (s) => { const p = playbackText(s); return <Lines main={p.mode} sub={p.reason} /> },
    },
    {
      id: 'client', header: 'Client', defaultWidth: 180, minWidth: 120, sortValue: (s) => s.client?.name.toLowerCase(),
      render: (s) => <ClientCell name={s.client?.name ?? ''} unnamed="Not named" />,
    },
    {
      id: 'bitrate', header: 'Bitrate', defaultWidth: 110, minWidth: 90, sortValue: (s) => s.bitrate_bps,
      render: (s) => (s.bitrate_bps === undefined ? <Pill>Idle</Pill> : <Lines main={formatBitrate(s.bitrate_bps)} numeric />),
    },
    {
      id: 'started', header: 'Started', defaultWidth: 120, minWidth: 100, sortValue: (s) => new Date(s.started_at).getTime(),
      cellTitle: (s) => momentText(s.started_at), render: (s) => <Lines main={when(s.started_at, now)} mainTitle={momentText(s.started_at)} numeric />,
    },
    {
      id: 'last', header: 'Last request', defaultWidth: 130, minWidth: 100, sortValue: (s) => new Date(s.last_seen_at).getTime(),
      cellTitle: (s) => momentText(s.last_seen_at), render: (s) => <Lines main={agoText(s.last_seen_at, now)} mainTitle={momentText(s.last_seen_at)} numeric />,
    },
  ]
}

/** Who is watching now: the open playback sessions, refreshed every few seconds while the tab is open, and the server's
    send speed and open streams over the last 24 hours. It has no range, so the page hides its filter row. */
export function LiveTab() {
  const streams = useStreams()
  const metrics = useMetricsHistory()
  const now = useNow(5_000)
  const phone = usePhoneLayout()
  const prefs = useTablePrefs(TABLE_STORE, [])
  const [search, setSearch] = useState('')
  const [group, setGroup] = useState<LiveGroup>('none')
  const [sort, setSort] = useState<LiveSort>({ id: 'started', dir: 'desc' })
  const [openId, setOpenId] = useState<string>()
  // The last copy of the open session: it stays readable after the session leaves the list.
  const [snapshot, setSnapshot] = useState<StreamSession>()
  const cols = useMemo(() => columns(now), [now])

  if (streams.isPending) return <TabSkeleton label="Loading the open sessions" />
  if (streams.isError) return <ErrorPanel error={streams.error} title="Could not load the open sessions" onRetry={() => void streams.refetch()} />

  const { items, active, transcodes } = streams.data
  const total = summarize(items, active, transcodes)
  const shown = searchSessions(items, search)
  const groups = groupSessions(shown, group)
  const current = items.find((s) => s.id === openId)
  const open = (id: string) => { setOpenId(id); setSnapshot(items.find((s) => s.id === id)) }
  const detail = current ?? (openId === snapshot?.id ? snapshot : undefined)

  const table = (rows: StreamSession[], label: string) => (
    <DataTable
      className="ins-table ins-sessions dt-flat"
      label={label}
      rows={rows}
      columns={cols}
      rowKey={(s) => s.id}
      sort={sort}
      onSortChange={(next) => setSort(next)}
      prefs={prefs}
      fit
      plainClickOpens
      onRowOpen={open}
    />
  )

  return (
    <div className="ins-tab" data-stale={streams.isPlaceholderData || undefined}>
      <Kpis about={`The open playback sessions, read every 5 seconds. Streams counts every open session, idle ones included. Send speed adds up the rates of the listed sessions over the last 10 seconds${total.capped ? `; moss lists at most ${items.length} of the ${count(active)} open sessions, so it is a lower figure` : ''}.`}>
        <Tile label="Send speed" value={total.bitrate > 0 ? formatBitrate(total.bitrate) : '0 kb/s'} note="Media sent to players now" />
        <Tile label="Streams" value={count(total.streams)} note="Open sessions" />
        <Tile label="Not transcoding" value={count(total.direct)} note="The video is sent as it is" />
        <Tile label="Transcoding" value={count(total.transcodes)} note="The video is converted" />
        <Tile label="Idle" value={count(total.idle)} note="No request for 30 seconds" />
      </Kpis>
      <Card
        title="Open sessions"
        about={items.length === 0 ? 'Who is playing what right now.' : `${plural(items.length, 'session', 'sessions')} open now. Click one for its details.`}
        actions={items.length > 0 && (
          <div className="ins-live-tools">
            <TextInput
              type="search"
              aria-label="Search sessions by user, title or client"
              placeholder="Search by user, title or client"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            <Segmented label="Group" options={GROUPS} labels={GROUP_LABEL} value={group} onChange={(v) => setGroup(v as LiveGroup)} />
          </div>
        )}
      >
        {items.length === 0 ? (
          <div className="ins-live-empty" role="status">
            <span className="ins-live-empty-icon" data-material="control" aria-hidden="true"><PlayIcon /></span>
            <div className="ins-live-empty-text">
              <p className="ins-live-empty-title">Nobody is watching right now</p>
              <p>A session shows here as soon as someone presses play.</p>
            </div>
          </div>
        ) : shown.length === 0 ? (
          <CardEmpty>{`No open session has a user, title or client that contains "${search.trim()}".`}</CardEmpty>
        ) : group === 'none' ? (
          table(shown, 'Open sessions')
        ) : (
          <div className="ins-groups">
            {groups.map((g) => (
              <section key={g.key} className="ins-group" aria-label={`Sessions of ${g.name}`}>
                <h3>
                  {g.name}
                  <span className="ins-muted">{` · ${plural(g.sessions.length, 'session', 'sessions')}, ${g.sessions.filter((s) => s.play_method === 'transcode').length} transcoding`}</span>
                </h3>
                {table(g.sessions, `Sessions of ${g.name}`)}
              </section>
            ))}
          </div>
        )}
      </Card>
      <History query={metrics} />
      {detail && (
        <Drawer
          variant={phone ? 'bottom' : 'side'}
          title={`${detail.user.name} is watching`}
          description={sessionTitle(detail.item)}
          onClose={() => setOpenId(undefined)}
        >
          <SessionDetail s={detail} ended={!current} now={now} />
        </Drawer>
      )}
    </div>
  )
}

/** The server over the last 24 hours, from the in-memory samples: media sent and open streams. */
function History({ query }: { query: ReturnType<typeof useMetricsHistory> }) {
  if (query.isPending) return null
  if (query.isError) {
    return <Card title="Last 24 hours" about="The server's send speed and open streams."><CardEmpty>Could not load the last 24 hours of metrics.</CardEmpty></Card>
  }
  const data: MetricsHistory = query.data
  // A bucket with no sample has no time of its own: it is placed from the first bucket that has one.
  const anchor = data.samples.findIndex((x) => x)
  const first = anchor < 0 ? 0 : Date.parse(data.samples[anchor]!.time)
  const points = data.samples.map((sample, i) => ({ sample, time: new Date(first + (i - anchor) * data.step_s * 1000) }))
  const hhmm = (d: Date) => d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
  const long = (d: Date) => `${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}, ${hhmm(d)}`
  const speed = (v: number) => `${formatBytes(v)}/s`
  return (
    <Pair>
      <Card title="Send speed, last 24 hours" about={`Media bytes sent on /video/ per second, averaged over ${data.step_s / 60} minutes. It is not the network card's traffic. The history starts when the server starts.`}>
        <LineChart
          label="Media send speed over the last 24 hours"
          category="Time"
          series={[{ id: 'speed', name: 'Send speed', color: 'accent' }]}
          points={points.map((p, i) => ({ key: String(i), label: hhmm(p.time), long: long(p.time), values: [p.sample?.net.out_bytes_per_s ?? 0] }))}
          format={speed}
          tick={(v) => (v === 0 ? '0' : speed(v)).replace('.0 ', ' ')}
          ticks={byteTicks}
          empty="The server sent no media in the last 24 hours."
        />
      </Card>
      <Card title="Open streams, last 24 hours" about="Open playback sessions at each sample, and how many of them transcoded. Idle sessions are counted.">
        <ColumnChart
          label="Open streams and transcodes over the last 24 hours"
          category="Time"
          series={[{ id: 'direct', name: 'Not transcoded', color: CHART_COLOR.direct }, { id: 'transcodes', name: 'Transcodes', color: CHART_COLOR.transcode }]}
          columns={points.map((p, i) => {
            const streams = p.sample?.streams ?? 0
            const transcodes = Math.min(streams, p.sample?.transcodes ?? 0)
            return { key: String(i), label: hhmm(p.time), long: long(p.time), values: [streams - transcodes, transcodes] }
          })}
          format={count}
          tick={count}
          empty="No stream was open in the last 24 hours."
        />
      </Card>
    </Pair>
  )
}

function Row({ name, children }: { name: string; children: ReactNode }) {
  return <><dt>{name}</dt><dd>{children}</dd></>
}

/** Everything the session carries: who and what, the source, what is sent, how, and when. */
function SessionDetail({ s, ended, now }: { s: StreamSession; ended: boolean; now: Date }) {
  const p = playbackText(s)
  const minutes = (ms: number) => `${Math.floor(ms / 60_000).toLocaleString()} min`
  return (
    <div className="ins-detail">
      {ended && <p className="ins-note" role="note">This session is no longer open. These are its last known details.</p>}
      <section aria-label="Session">
        <h3>Session</h3>
        <dl>
          <Row name="User">{s.user.name}</Row>
          <Row name="Title">{sessionTitle(s.item)}</Row>
          <Row name="Client">{s.client?.name ?? 'The playback request named no client'}</Row>
          <Row name="State">{s.idle ? 'Idle: no media request for 30 seconds' : 'Playing: media is being requested'}</Row>
          {s.duration_ms !== undefined && <Row name="Length">{minutes(s.duration_ms)}</Row>}
          {s.position_ms !== undefined && <Row name="Saved position">{minutes(s.position_ms)}</Row>}
        </dl>
      </section>
      <section aria-label="Source">
        <h3>Source</h3>
        <dl>
          <Row name="Video">{videoText(s.video) ?? 'Not reported'}</Row>
          <Row name="Audio">{audioText(s.audio) ?? 'Not reported'}</Row>
        </dl>
      </section>
      <section aria-label="Output">
        <h3>Output</h3>
        <dl>
          <Row name="Playback">{p.mode}</Row>
          {p.reason && <Row name={s.play_method === 'transcode' ? 'Why it transcodes' : 'Why the audio is converted'}>{p.reason}</Row>}
          <Row name="Sent as">{outputText(s)}</Row>
          <Row name="Bitrate">{s.bitrate_bps === undefined ? 'None: the session is idle' : `${formatBitrate(s.bitrate_bps)} over the last 10 seconds`}</Row>
        </dl>
      </section>
      <section aria-label="Delivery">
        <h3>Delivery</h3>
        <dl>
          <Row name="Protocol and packager">{deliveryText(s) ?? 'Not reported'}</Row>
          <Row name="Started"><time dateTime={s.started_at}>{momentText(s.started_at)}</time>{` (${agoText(s.started_at, now)})`}</Row>
          <Row name="Last request"><time dateTime={s.last_seen_at}>{momentText(s.last_seen_at)}</time>{` (${agoText(s.last_seen_at, now)})`}</Row>
          <Row name="Session id"><span className="ins-mono">{s.id}</span></Row>
        </dl>
      </section>
    </div>
  )
}
