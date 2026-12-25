import { useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { useQueryClient } from '@tanstack/react-query'
import { AddIcon, DownloadIcon, EmptyState, ErrorPanel, LayoutIcon, LeaveGuard, Menu, MoreIcon, PageHeader, PencilIcon, ResetIcon, ScanIcon, SkeletonBar, Surface, UploadIcon, scrollBehavior, useAcquisition, useNow } from '@kow/shared'
import { useDashboard, type Dashboard as DashboardData } from '../api/queries/jobs'
import { useScanAllLibraries } from '../api/queries/libraries'
import { Attributions } from '../components/Attributions'
import { pageLead } from '../components/PageLead'
import { Gallery } from './dashboard/Gallery'
import { RefreshControl } from './dashboard/RefreshControl'
import { SIZE_LABEL, widgetDef, type WidgetId, type WidgetSize } from './dashboard/catalog'
import {
  DEFAULT_LAYOUT, addWidget, canAdd, chooseOption, removeWidget, reorder, resizeWidget, sameLayout, shownList, withKeys, type Placed, type Shown,
} from './dashboard/layout'
import { ShareLayout, UseLayout } from './dashboard/LayoutTransfer'
import { ago, attentionOf } from './dashboard/model'
import { useLayout } from './dashboard/useLayout'
import { usePageGrid } from './dashboard/usePageGrid'
import { AttentionBand } from './dashboard/Widget'
import { WidgetGrid, cellData, focusOnMount, nameOf } from './dashboard/WidgetGrid'
import { momentText } from '../dates'
import './insights/Insights.css'
import './pages.css'
import './Dashboard.css'

/** The shape of the page while the first response is on its way: the person's own grid, in flat bars. */
function Skeleton({ items }: { items: readonly Shown[] }) {
  return (
    <div role="status" aria-label="Loading the dashboard" aria-busy="true">
      <ul className="dash-grid" aria-hidden="true">
        {items.map((w) => (
          <li key={w.key} className="dash-cell" {...cellData(w)}>
            <Surface variant="data" className="dash-w" data-cell=""><SkeletonBar className="ins-sk-title" /></Surface>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** The Dashboard's widgets: the layout the person saved, and edit mode to change it. Edit mode works on a copy: Done saves
    it, Cancel drops it. What needs attention is not a widget, so nobody can hide a problem. */
function Widgets({ data, items, page, draft, setDraft, onStart, onEnd, saveOption }: {
  data: DashboardData
  items: readonly Shown[]
  /** The grid that the page has room for now. */
  page: ReturnType<typeof usePageGrid>
  draft: Placed[] | null
  setDraft: (next: Placed[]) => void
  onStart: () => void
  onEnd: (save: boolean) => void
  /** Saves a choice made in a widget outside edit mode. */
  saveOption: (key: string, option: string) => void
}) {
  const acquisition = useAcquisition()
  const grid = useRef<HTMLUListElement>(null)
  const addButton = useRef<HTMLButtonElement>(null)
  const [gallery, setGallery] = useState(false)
  const [transfer, setTransfer] = useState<'share' | 'use' | null>(null)
  const [said, setSaid] = useState('')
  const attention = attentionOf(data, data.libraries)

  const find = (key: string) => items.find((w) => w.key === key)!
  const cell = (key: string) => grid.current?.querySelector<HTMLElement>(`[data-key="${key}"]`)
  const bringIntoView = (key: string) => requestAnimationFrame(() => cell(key)?.scrollIntoView?.({ block: 'nearest', behavior: scrollBehavior() }))
  const edit = draft ? {
    onOrder: (key: string, order: string[], by: 'hand' | 'key') => {
      setDraft(reorder(draft, order))
      setSaid(`${nameOf(find(key))} is at place ${order.indexOf(key) + 1} of ${order.length}.`)
      // By hand it is where the person looks.
      if (by === 'key') bringIntoView(key)
    },
    onSize: (key: string, size: WidgetSize, order?: string[]) => {
      const next = resizeWidget(draft, key, size)
      setDraft(order ? reorder(next, order) : next)
      setSaid(`${nameOf(find(key))} is now ${SIZE_LABEL[size]}.`)
      if (!order) bringIntoView(key)
    },
    onRemove: (key: string) => {
      // The focus goes to the next widget's Remove, or the one before, before this one goes away.
      const el = cell(key)
      const next = (el?.nextElementSibling ?? el?.previousElementSibling)?.querySelector<HTMLElement>('.dash-edit-remove')
      ;(next ?? addButton.current)?.focus()
      setDraft(removeWidget(draft, key))
      setSaid(`${nameOf(find(key))} removed.`)
    },
  } : undefined

  // The gallery closes and the new widget, at the end of the page, scrolls into view and takes the focus.
  const add = (id: WidgetId, size: WidgetSize) => {
    if (!draft) return
    const next = addWidget(draft, id, size)
    const key = next.at(-1)?.key
    flushSync(() => {
      setDraft(next)
      setGallery(false)
      setSaid(`${widgetDef(id).name} added, ${SIZE_LABEL[size]}.`)
    })
    const el = key && cell(key)
    if (!el) return
    el.dataset.arriving = ''
    const lift = el.querySelector('.dash-lift')
    const arrived = (event: Event) => {
      // The controls of the widget fade in by themselves, and are ready first.
      if (event.target !== lift) return
      el.removeEventListener('animationend', arrived)
      delete el.dataset.arriving
    }
    el.addEventListener('animationend', arrived)
    requestAnimationFrame(() => {
      el.scrollIntoView?.({ block: 'center', behavior: scrollBehavior() })
      el.querySelector<HTMLElement>('.dash-edit-grip')?.focus({ preventScroll: true })
    })
  }

  return (
    <>
      <AttentionBand items={attention} />
      {draft && (
        <div ref={focusOnMount} className="dash-edit-bar" data-material="menu" role="group" aria-label="Edit the Dashboard" tabIndex={-1}>
          <button ref={addButton} type="button" className="btn" onClick={() => setGallery(true)}><AddIcon /><span>Add{' '}<span className="dash-edit-more">widget</span></span></button>
          <Menu
            label="More for the layout" triggerLabel="More for the layout" triggerTitle="More" triggerClassName="icon-btn" alignStart
            items={[
              { label: 'Share this layout', icon: <UploadIcon />, onSelect: () => setTransfer('share') },
              { label: 'Use a shared layout', icon: <DownloadIcon />, onSelect: () => setTransfer('use') },
              'separator',
              { label: 'Reset to default', icon: <ResetIcon />, onSelect: () => { setDraft(withKeys(DEFAULT_LAYOUT)); setSaid('The default layout is back. Done saves it.') } },
            ]}
          >
            <MoreIcon />
          </Menu>
          <span className="dash-edit-end">
            <button type="button" className="btn" onClick={() => onEnd(false)}>Cancel</button>
            <button type="button" className="btn primary" onClick={() => onEnd(true)}>Done</button>
          </span>
        </div>
      )}
      {items.length === 0 ? (
        <EmptyState icon={<LayoutIcon />}>
          {draft ? 'There are no widgets. Select Add widget to choose one.' : 'There are no widgets. Select Edit to add some, or to go back to the default.'}
        </EmptyState>
      ) : (
        <WidgetGrid
          ref={grid}
          items={items}
          columns={page.columns}
          data={data}
          attention={attention}
          edit={edit}
          covered={gallery || transfer !== null}
          onEdit={onStart}
          onOption={(key, option) => {
            if (!draft) return saveOption(key, option)
            setDraft(chooseOption(draft, key, option))
            const { id } = find(key)
            setSaid(`${widgetDef(id).name} shows the ${widgetDef(id).choice?.titles[option]}.`)
          }}
        />
      )}
      {draft && gallery && (
        <Gallery
          acquisition={acquisition} present={new Set(draft.map((w) => w.id))} canAdd={(id) => canAdd(draft, id)} grid={page} data={data} attention={attention}
          onAdd={add} onClose={() => setGallery(false)}
        />
      )}
      {draft && transfer === 'share' && <ShareLayout list={draft} onClose={() => setTransfer(null)} />}
      {draft && transfer === 'use' && (
        <UseLayout
          columns={page.columns}
          onClose={() => setTransfer(null)}
          onUse={(widgets) => {
            setDraft(withKeys(widgets))
            setTransfer(null)
            setSaid('The shared layout is on the page. Done saves it, Cancel brings yours back.')
          }}
        />
      )}
      <p className="dash-sr" aria-live="polite">{said}</p>
    </>
  )
}

export function Dashboard() {
  const query = useDashboard()
  const { data, isPending, error } = query
  const client = useQueryClient()
  const scanAll = useScanAllLibraries()
  const now = useNow()
  const acquisition = useAcquisition()
  const layout = useLayout()
  const page = useRef<HTMLDivElement>(null)
  const pageGrid = usePageGrid(page)
  const [draft, setDraft] = useState<Placed[] | null>(null)
  // After edit mode the focus goes back to the Edit button.
  const [edited, setEdited] = useState(false)
  const items = shownList(draft ?? layout.list, acquisition)
  const libraries = data?.libraries ?? []
  const start = () => { if (data) setDraft(layout.list) }
  const end = (save: boolean) => {
    if (save && draft) layout.save(draft)
    setDraft(null)
    setEdited(true)
  }
  // Refresh reads everything on the page again: the dashboard, and what each widget loads by itself.
  const refresh = () => void client.invalidateQueries({ type: 'active' })
  return (
    <div ref={page} className="page-head dash-page">
      <PageHeader
        title="Dashboard"
        {...pageLead('dashboard')}
        actions={
          <div className="kow-page-actions dash-actions">
            {data && (
              <time className="dash-muted dash-updated" dateTime={data.generated_at} title={momentText(data.generated_at)}>
                Updated {ago(data.generated_at, now)}
              </time>
            )}
            <RefreshControl onRefresh={refresh} busy={query.isFetching} label={query.isFetching && !isPending ? 'Refreshing…' : 'Refresh'} />
            {!draft && (
              <button ref={edited ? focusOnMount : undefined} type="button" className="btn" onClick={start} disabled={!data}>
                <PencilIcon />Edit
              </button>
            )}
            <button
              type="button"
              className="btn primary"
              onClick={() => scanAll.mutate(libraries.map((l) => l.id))}
              disabled={scanAll.isPending || libraries.length === 0}
            >
              <ScanIcon />Scan all libraries
            </button>
          </div>
        }
      />
      {isPending ? (
        <Skeleton items={items} />
      ) : error ? (
        <ErrorPanel error={error} title="Could not load the dashboard" onRetry={() => void query.refetch()} />
      ) : (
        <Widgets
          data={data}
          items={items}
          page={pageGrid}
          draft={draft}
          setDraft={setDraft}
          onStart={start}
          onEnd={end}
          saveOption={(key, option) => layout.save(chooseOption(layout.list, key, option))}
        />
      )}
      {draft && !sameLayout(draft, layout.list) && <LeaveGuard what="The new layout of the Dashboard is not saved." onDiscard={() => setDraft(null)} />}
      {/* The licence lines of the data on this page are not a widget: they stay whatever the person chooses. */}
      <Attributions className="dash-licences" />
    </div>
  )
}
