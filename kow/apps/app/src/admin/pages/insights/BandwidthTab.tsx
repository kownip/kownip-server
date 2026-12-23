import { useState } from 'react'
import { Segmented, Tile } from '@kow/shared'
import { useInsightsBandwidth } from '../../api/queries/insights'
import { BarList, ColumnChart, byteTicks } from '../../components/charts'
import { formatBytes } from '../librariesModel'
import { AUDIO_LABEL, ENCODER_KIND_LABEL, SUBTITLE_LABEL, named } from './deliveryModel'
import { Card, CardPart, Kpis, Pair, TabBody, type TabProps } from './InsightsParts'
import { count, everyUtcDay, plural, shareOf, utcDay } from './insightsModel'

type Measure = 'bytes' | 'speed'
const MEASURE_LABEL: Record<Measure, string> = { bytes: 'Data sent', speed: 'Peak speed' }

const sessions = (n: number) => `${count(n)} ${n === 1 ? 'session' : 'sessions'}`
const speed = (bytesPerS: number) => `${formatBytes(bytesPerS)}/s`

/** What the server sent: media bytes per UTC day and the day's fastest moment, and who received the most. */
export function BandwidthTab({ filters, all }: TabProps) {
  const query = useInsightsBandwidth(filters)
  const [measure, setMeasure] = useState<Measure>('bytes')
  return (
    <TabBody query={query} what="the bandwidth figures" all={all}>
      {({ summary, days, users, transcodes, networks }) => (
        <>
          <Kpis about="Media bytes the server sent to players, from its daily record. These figures count the whole server: the library and user filters do not apply.">
            <Tile label="Data sent" value={formatBytes(summary.bytes)} />
            <Tile label="Daily average" value={formatBytes(summary.daily_avg_bytes)} note={`Over ${days.length.toLocaleString()} ${days.length === 1 ? 'day' : 'days'} with a record`} />
            <Tile
              label="Peak speed"
              value={speed(summary.peak_bytes_per_s)}
              note={summary.peak_day ? `On ${utcDay.long(summary.peak_day)}` : 'No peak recorded in this range'}
            />
          </Kpis>
          <Card
            title="Per day"
            about="Data sent on each day (UTC), or the fastest the server sent that day. The speed is read every 10 seconds, so a shorter burst can be missed. Whole server."
            actions={<Segmented label="Measure" options={['bytes', 'speed']} labels={MEASURE_LABEL} value={measure} onChange={(v) => setMeasure(v as Measure)} />}
          >
            <ColumnChart
              label={measure === 'bytes' ? 'Data sent per day, whole server' : 'Peak send speed per day, whole server'}
              category="Day"
              series={[{ id: measure, name: MEASURE_LABEL[measure], color: 'accent' }]}
              columns={everyUtcDay(days).map(({ day, record }) => ({
                key: day,
                label: utcDay.short(day),
                long: utcDay.long(day),
                values: record && [measure === 'bytes' ? record.bytes : record.peak_bytes_per_s],
              }))}
              format={measure === 'bytes' ? formatBytes : speed}
              tick={(v) => (v === 0 ? '0' : measure === 'bytes' ? formatBytes(v) : speed(v)).replace('.0 ', ' ')}
              ticks={byteTicks}
              empty="The server recorded no data sent in this range."
            />
          </Card>
          <Pair>
            <Card
              title="Video encoder"
              about={`How the video was re-encoded in the ${plural(transcodes.sessions, 'transcoded session', 'transcoded sessions')} of this range: on a hardware encoder or on the processor, and which encoder.`}
            >
              <CardPart title="Hardware or processor">
                <BarList
                  label="Transcoded sessions by kind of video encoder"
                  ordered
                  items={transcodes.encoder_kinds.map((k) => ({ key: k.name, name: named(ENCODER_KIND_LABEL, k), value: k.count, display: sessions(k.count) }))}
                  empty="No session re-encoded its video in this range."
                />
              </CardPart>
              <CardPart title="Encoder">
                <BarList
                  label="Transcoded sessions by video encoder"
                  ordered
                  items={transcodes.encoders.map((e) => ({ key: e.name, name: <span className="ins-mono">{e.name}</span>, value: e.count, display: sessions(e.count) }))}
                  empty="No encoder was recorded in this range."
                />
              </CardPart>
            </Card>
            <Card
              title="Tone mapping"
              about="A transcode that maps an HDR picture down to SDR so a screen that cannot show HDR still gets correct colours. It costs more processor or GPU time than a plain transcode."
            >
              <BarList
                label="Transcoded sessions by tone mapping"
                items={
                  transcodes.sessions === 0
                    ? []
                    : [
                        { key: 'mapped', name: 'Tone mapped from HDR to SDR', value: transcodes.tone_mapped, display: sessions(transcodes.tone_mapped), detail: `${shareOf(transcodes.tone_mapped, transcodes.sessions)} of transcoded sessions` },
                        { key: 'plain', name: 'Not tone mapped', value: transcodes.sessions - transcodes.tone_mapped, display: sessions(transcodes.sessions - transcodes.tone_mapped) },
                      ]
                }
                empty="No session transcoded in this range."
              />
            </Card>
          </Pair>
          <Pair>
            <Card
              title="Subtitle burn-ins"
              about="How subtitles reached the player in every session. A burned-in subtitle is drawn into the picture, which forces a transcode."
            >
              <CardPart title="Delivery">
                <BarList
                  label="Sessions by how subtitles were delivered"
                  ordered
                  items={transcodes.subtitles.map((c) => ({ key: c.name, name: named(SUBTITLE_LABEL, c), value: c.count, display: sessions(c.count) }))}
                  empty="No subtitle delivery was recorded in this range."
                />
              </CardPart>
              <CardPart title="Format of the burned-in subtitles">
                <BarList
                  label="Sessions with a burned-in subtitle, by subtitle format"
                  ordered
                  items={transcodes.burned_formats.map((c) => ({ key: c.name, name: <span className="ins-mono">{c.name}</span>, value: c.count, display: sessions(c.count) }))}
                  empty="No session burned a subtitle into the picture in this range."
                />
              </CardPart>
            </Card>
            <Card title="Delivered resolution" about="The picture size the player received in the transcoded sessions, largest first. A size below the source means the server scaled the video down.">
              <BarList
                label="Transcoded sessions by delivered resolution"
                items={transcodes.delivered.map((c) => ({ key: c.name, name: c.name, value: c.count, display: sessions(c.count) }))}
                empty="No session transcoded in this range."
              />
            </Card>
          </Pair>
          <Pair>
            <Card title="Audio" about="What the server did to the audio track in every session: sent it as it is, or converted it to a format the player can use.">
              <BarList
                label="Sessions by audio handling"
                ordered
                items={transcodes.audio.map((c) => ({ key: c.name, name: named(AUDIO_LABEL, c), value: c.count, display: sessions(c.count) }))}
                empty="No audio handling was recorded in this range."
              />
            </Card>
            <Card
              title="Remote and local players"
              about="Sessions and the media bytes they received, by where the player was: outside the server's local networks (remote) or inside them. A session whose address is unknown counts as local."
            >
              <BarList
                label="Data received by where the player was"
                items={networks.map((n) => ({
                  key: n.name,
                  name: n.name === 'remote' ? 'Remote, outside the local networks' : 'Local',
                  value: n.bytes,
                  display: formatBytes(n.bytes),
                  detail: sessions(n.sessions),
                }))}
                empty="No session in this range."
              />
            </Card>
          </Pair>
          <Card title="Data per person" about="The media bytes each person's players received in this range, most first, at most 10. This list follows the filters.">
            <BarList
              label="Data received per person"
              ordered
              items={users.map((u) => ({ key: u.id, name: u.name, value: u.bytes, display: formatBytes(u.bytes) }))}
              empty="Nobody received any data in this range."
            />
          </Card>
        </>
      )}
    </TabBody>
  )
}
