import { useMemo } from 'react'
import { PageHeader, Select, useNow, usePhoneLayout } from '@kow/shared'
import { useInsightsDevices, useInsightsHistory, type InsightsHistoryFilters } from '../../api/queries/insights'
import { DataTable } from '../../components/DataTable'
import { pageLead } from '../../components/PageLead'
import { PLAYBACK_PATH, PLAYBACK_SETTINGS } from '../../components/navItems'
import { SectionGear } from '../../components/SectionNav'
import { SettingsToggle } from '../../components/SettingsToggle'
import { Pagination } from '../../components/Pagination'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { choice, RangeDetails, ScopeFilters, ViewActions } from './InsightsFilterBar'
import { DetailHost, parseTitleParam } from './InsightsDetail'
import { Card, CardEmpty, TabBody } from './InsightsParts'
import { historyColumns } from './SessionCells'
import { HISTORY_KEYS, HISTORY_PAGE_SIZE } from './historyModel'
import { PLAY_METHODS, PLAY_METHOD_LABEL, isPlayMethod } from './deliveryModel'
import { plural } from './insightsModel'
import { useInsightsView } from './useInsightsView'
import '../pages.css'
import './Insights.css'
import './History.css'

const TABLE_STORE = localStorageTablePrefs('kow.admin.insights.history.table')

type Result = 'started' | 'failed'

const RESULT_LABEL: Record<Result, string> = { started: 'Sent Media', failed: 'Never sent media' }

const isResult = (v: string | null): v is Result => v === 'started' || v === 'failed'

/** The play history: one row per playback session that started in the range, newest first, a page at a
    time. It has the Insights range controls and filters, and a title or a person in a row opens
    their sheet. The view lives in the address, like Insights: `?range=…&user=…&library=…&method=transcode&result=failed
    &client=Apple%20TV&title_kind=movie&title_id=…`. */
export function History() {
  const view = useInsightsView(HISTORY_KEYS)
  const { params, update, set, filters, tz, all } = view
  const methodParam = params.get('method')
  const resultParam = params.get('result')
  const method = isPlayMethod(methodParam) ? methodParam : null
  const result = isResult(resultParam) ? resultParam : null
  const client = params.get('client') || null
  const kind = params.get('title_kind')
  const titleId = params.get('title_id')
  const narrowed = parseTitleParam(kind && titleId ? `${kind}:${titleId}` : null)

  const query: InsightsHistoryFilters = {
    ...filters,
    ...(method ? { play_method: method } : {}),
    ...(result ? { failed_start: result === 'failed' } : {}),
    ...(client ? { client_name: client } : {}),
    ...(narrowed ? { title_kind: narrowed.kind, title_id: narrowed.id } : {}),
  }

  const { query: history, page, pages, go } = useInsightsHistory(query, HISTORY_PAGE_SIZE)
  const clients = useInsightsDevices(filters).data?.clients ?? []
  const prefs = useTablePrefs(TABLE_STORE, [])

  const filtered = view.filtered || !!method || !!result || !!client || !!narrowed
  const phone = usePhoneLayout()
  const own = (method ? 1 : 0) + (result ? 1 : 0) + (client ? 1 : 0)

  // Today and Yesterday in the Started column move on at midnight.
  const now = useNow(60_000)
  const columns = useMemo(() => historyColumns({ tz, now, person: true }), [tz, now])

  const ownFilters = (
    <>
      <Select
        name="Method"
        value={method ? PLAY_METHOD_LABEL[method] : 'All Methods'}
        items={[
          choice('All Methods', !method, () => set('method', null)),
          ...PLAY_METHODS.map((m) => choice(PLAY_METHOD_LABEL[m], m === method, () => set('method', m))),
        ]}
      />
      <Select
        name="Result"
        value={result ? RESULT_LABEL[result] : 'All Sessions'}
        items={[
          choice('All Sessions', !result, () => set('result', null)),
          ...(['started', 'failed'] as const).map((r) => choice(RESULT_LABEL[r], r === result, () => set('result', r))),
        ]}
      />
      <Select
        name="Client"
        value={client ?? 'All Clients'}
        items={[
          choice('All Clients', !client, () => set('client', null)),
          ...(client && !clients.some((c) => c.name === client) ? [choice(client, true, () => undefined)] : []),
          ...clients.map((c) => choice(c.name, c.name === client, () => set('client', c.name))),
        ]}
      />
    </>
  )

  return (
    <DetailHost filters={filters} all={all}>
      <div className="page-head ins-page">
        <PageHeader
          title="Playback"
          {...pageLead('history')}
          actions={
            <ViewActions
              view={view}
              filtered={filtered}
              filters={ownFilters}
              active={own}
              // Settings: the labelled button on a wide page, the icon on a phone. Each shows only at its own width.
              end={
                <>
                  <SettingsToggle open={false} page={PLAYBACK_PATH} settings={PLAYBACK_SETTINGS} title="Playback Settings" />
                  <SectionGear page={PLAYBACK_PATH} />
                </>
              }
            />
          }
        />
        <div className="ins-view">
          <RangeDetails view={view} />
          {!phone && <ScopeFilters view={view}>{ownFilters}</ScopeFilters>}
          {narrowed && (
            <p className="ins-note ins-narrowed" role="note">
              <span>
                {`Only the plays of ${history.data?.items.find((s) => s.title?.id === narrowed.id)?.title?.title ?? 'one title'}`}
                {narrowed.kind === 'series' ? ' (every episode)' : ''}.
              </span>
              <button type="button" className="btn ghost" onClick={() => update((p) => { p.delete('title_kind'); p.delete('title_id') })}>Show Every Title</button>
            </p>
          )}
          <div className="ins-panel">
            <TabBody query={history} what="the play history" all={all}>
              {(data) => (
                <Card
                  title="Plays"
                  about="Each row is one playback session that started in this range, newest first. Watched is how far the picture moved forward, over the length of the session under it. Completion says if the person finished the title."
                >
                  {data.items.length === 0 ? (
                    <CardEmpty>
                      {filtered ? 'No session in this range matches the filters.' : 'No playback session started in this range.'}
                    </CardEmpty>
                  ) : (
                    <>
                      <p className="ins-count" role="status">{plural(data.total, 'session', 'sessions')}</p>
                      <DataTable
                        className="ins-table ins-sessions dt-flat"
                        label="Playback Sessions, Newest First"
                        rows={data.items}
                        columns={columns}
                        rowKey={(s) => s.session_id}
                        serverPage={data.page}
                        prefs={prefs}
                        fit
                      />
                    </>
                  )}
                  <Pagination
                    label="History Pages"
                    page={page}
                    pages={pages}
                    busy={history.isPlaceholderData}
                    onPage={go}
                  />
                </Card>
              )}
            </TabBody>
          </div>
        </div>
      </div>
    </DetailHost>
  )
}
