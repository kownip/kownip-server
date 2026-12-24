/* The Downloads page: what is downloading now (the queue), and its other pages under one tab strip: History,
   Blocklist, Indexers and Clients (kownip's own downloaders and the other programs). */
import { useSearchParams } from 'react-router'
import { usePhone, PageHeader } from '@kow/shared'
import { LineTabs, lineTabIds } from '../components/LineTabs'
import { DOWNLOAD_PATH, DOWNLOAD_SETTINGS, DOWNLOAD_VIEWS } from '../components/navItems'
import { SectionGear, SectionNav } from '../components/SectionNav'
import { SettingsToggle } from '../components/SettingsToggle'
import { Navigate, useNavigate } from '../router'
import { ClientsPanel, IndexersPanel } from './acquisition/ConnectionPanels'
import { GrabsPanel } from './acquisition/GrabsPanel'
import { BlocklistPanel, HistoryPanel } from './acquisition/HistoryPanels'
import { QueuePanel } from './acquisition/QueuePanel'
import './pages.css'
import './Acquisition.css'
import { pageLead } from '../components/PageLead'

type View = 'queue' | 'history' | 'blocklist' | 'indexers' | 'clients'

const PANELS = { history: HistoryPanel, blocklist: BlocklistPanel, indexers: IndexersPanel, clients: ClientsPanel }

/** The Downloads page (the queue, no tabs, or some downloads a link names) and its other pages, one route each under one tab strip. Its pages are in
    the side rail, and in the selector under the title where the rail is a bottom bar. */
export function Download({ view = 'queue' }: { view?: View }) {
  // The rail is a bottom bar: SectionNav lists the pages.
  const bar = usePhone()
  // An old link names the page in the query (`/download?tab=history`).
  const params = useSearchParams()[0]
  const old = params.get('tab')
  // A link to some downloads: one request's (`?request=`), or one grab, among its request's (`?grab=`).
  const request = params.get('request') || undefined
  const grab = params.get('grab') || undefined
  const navigate = useNavigate()
  if (view === 'queue' && (old === 'history' || old === 'blocklist')) return <Navigate to={`${DOWNLOAD_PATH}/${old}`} replace />
  const Panel = view === 'queue' ? null : PANELS[view]
  return (
    <div className="list-page page-head acquisition-page">
      <PageHeader
        title="Downloads"
        {...pageLead(`download.${view}`)}
        actions={<SettingsToggle open={false} page={DOWNLOAD_PATH} settings={DOWNLOAD_SETTINGS} title="Downloads settings" />}
        phoneActions={<SectionGear page={DOWNLOAD_PATH} />}
      />
      <SectionNav page={DOWNLOAD_PATH} />
      {Panel === null ? (
        <section className="acq-view" aria-label={request || grab ? 'Downloads' : 'Queue'}>
          {request || grab ? <GrabsPanel key={`${request ?? ''}:${grab ?? ''}`} request={request} grab={grab} /> : <QueuePanel />}
        </section>
      ) : (
        <>
          {!bar && (
            <LineTabs label="Downloads pages" prefix="dl" tabs={DOWNLOAD_VIEWS.map((v) => ({ id: v.id, label: v.label }))} value={view} onChange={(id) => navigate(`${DOWNLOAD_PATH}/${id}`, { replace: true })} />
          )}
          <div role="tabpanel" id={lineTabIds('dl', view).panel} aria-label={bar ? DOWNLOAD_VIEWS.find((v) => v.id === view)?.label : undefined} aria-labelledby={bar ? undefined : lineTabIds('dl', view).tab} className="acq-view">
            <Panel />
          </div>
        </>
      )}
    </div>
  )
}
