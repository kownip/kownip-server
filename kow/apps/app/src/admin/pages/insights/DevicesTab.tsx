import { Tile, useNow } from '@kow/shared'
import { useInsightsDevices } from '../../api/queries/insights'
import { BarList } from '../../components/charts'
import { PLAY_METHOD_ABOUT, directShare, methodSplit, transcodeReasonText } from './deliveryModel'
import { Card, Kpis, MiniTable, Pair, TabBody, type TabProps } from './InsightsParts'
import { count, shareOf } from './insightsModel'
import { when } from '../../dates'

const sessions = (n: number) => `${count(n)} ${n === 1 ? 'session' : 'sessions'}`

/** How sessions were delivered: direct play, direct stream and transcode, by client, version, resolution and codec, and
    why streams transcoded. Everything here counts sessions, not plays. */
export function DevicesTab({ filters, all }: TabProps) {
  const query = useInsightsDevices(filters)
  const now = useNow()
  const minimum = filters.min_sessions ?? 0
  return (
    <TabBody query={query} what="the device figures" all={all}>
      {(data) => {
        const { summary } = data
        return (
          <>
            <Kpis about={`A session is one player that opened a title. ${PLAY_METHOD_ABOUT}${minimum > 0 ? ` The lists leave out rows with fewer than ${count(minimum)} sessions; these figures count every session.` : ''}`}>
              <Tile label="Sessions" value={count(summary.sessions)} />
              <Tile label="Direct play" value={shareOf(summary.direct_play, summary.sessions)} note={sessions(summary.direct_play)} />
              <Tile label="Direct stream" value={shareOf(summary.direct_stream, summary.sessions)} note={sessions(summary.direct_stream)} />
              <Tile label="Transcode" value={shareOf(summary.transcode, summary.sessions)} note={sessions(summary.transcode)} />
            </Kpis>
            <Card
              title="Play method by client"
              about="For each client, how many sessions were direct play, direct stream and transcode, and the share that did not transcode. A client with a low share cannot play the files as they are."
            >
              {data.clients.length === 0 ? (
                <p className="chart-empty chart-empty-list">{minimum > 0 ? 'No client reached the minimum number of sessions.' : 'No client has sessions to compare in this range.'}</p>
              ) : (
                <MiniTable
                  label="Sessions by client and play method"
                  heads={['Client', 'Direct play', 'Direct stream', 'Transcode', 'Not transcoded']}
                  rows={data.clients.map((c) => ({
                    key: c.name,
                    cells: [c.name, count(c.direct_play), count(c.direct_stream), count(c.transcode), directShare(c)],
                  }))}
                />
              )}
            </Card>
            <Pair>
              <Card title="Clients" about="The apps and browsers that played, most sessions first, at most 20.">
                <BarList
                  label="Clients by sessions"
                  ordered
                  items={data.clients.map((c) => ({
                    key: c.name,
                    name: c.name,
                    value: c.sessions,
                    display: sessions(c.sessions),
                    detail: `${methodSplit(c)} · last seen ${when(c.last_seen_at, now)}`,
                  }))}
                  empty="No client played anything in this range."
                />
              </Card>
              <Card title="Client versions" about="Each client with the version it reported, most sessions first, at most 20. A client that sent no version is listed without one.">
                <BarList
                  label="Client versions by sessions"
                  ordered
                  items={data.client_versions.map((c) => ({
                    key: `${c.name}\u0000${c.version}`,
                    name: c.version ? `${c.name} ${c.version}` : c.name,
                    value: c.sessions,
                    display: sessions(c.sessions),
                    detail: `${methodSplit(c)} · last seen ${when(c.last_seen_at, now)}`,
                  }))}
                  empty="No client version was recorded in this range."
                />
              </Card>
            </Pair>
            <Card title="Transcode reasons" about="Why the server converted the video instead of sending the file, most sessions first.">
              <BarList
                label="Transcode reasons by sessions"
                ordered
                items={data.reasons.map((r) => ({ key: r.name, name: transcodeReasonText(r.name), value: r.count, display: sessions(r.count) }))}
                empty="No session transcoded in this range."
              />
            </Card>
            <Pair>
              <Card title="Resolution" about="The picture size of the source files that played, largest first.">
                <BarList
                  label="Sessions by source resolution"
                  items={data.resolutions.map((r) => ({ key: r.name, name: r.name, value: r.sessions, display: sessions(r.sessions), detail: methodSplit(r) }))}
                  empty="No session in this range."
                />
              </Card>
              <Card title="Video codec" about="The video codec of the source files that played, most sessions first.">
                <BarList
                  label="Sessions by source video codec"
                  ordered
                  items={data.codecs.map((c) => ({ key: c.name, name: c.name, value: c.sessions, display: sessions(c.sessions), detail: methodSplit(c) }))}
                  empty="No session in this range."
                />
              </Card>
            </Pair>
          </>
        )
      }}
    </TabBody>
  )
}
