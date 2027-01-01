import { useLayoutEffect, useRef, useState } from 'react'
import { AddIcon, CheckIcon, Drawer, Surface, TextInput, usePhoneLayout } from '@kow/shared'
import type { Dashboard as DashboardData } from '../../api/queries/jobs'
import { GROUPS, GROUP_LABEL, SIZE_LABEL, WIDGET_IDS, isFigure, widgetDef, type WidgetId, type WidgetSize } from './catalog'
import { cellSizeOf, sizesOn, type gridAt } from './layout'
import type { Attention } from './model'
import { PreviewData, WidgetPreview } from './Preview'
import { SizeCarousel } from './SizeCarousel'
import { SketchOf } from './Sketch'

interface GalleryProps {
  acquisition: boolean
  /** The widgets that are on the page now. */
  present: ReadonlySet<string>
  canAdd: (id: WidgetId) => boolean
  grid: ReturnType<typeof gridAt>
  data: DashboardData
  attention: Attention[]
  onAdd: (id: WidgetId, size: WidgetSize) => void
  onClose: () => void
}

/** The gallery of Add widget, in two steps in one dialog, as on a phone's home screen: choose a widget, then its size. */
export function Gallery(props: GalleryProps) {
  const phone = usePhoneLayout()
  const [find, setFind] = useState('')
  const [chosen, setChosen] = useState<WidgetId | null>(null)
  const [size, setSize] = useState<WidgetSize | null>(null)
  const body = useRef<HTMLDivElement>(null)
  /** Where the list was scrolled to, and the widget that was chosen: going back returns there. */
  const left = useRef<{ top: number; id: WidgetId } | null>(null)

  const choose = (id: WidgetId) => {
    left.current = { top: body.current?.scrollTop ?? 0, id }
    setChosen(id)
    setSize(null)
  }
  useLayoutEffect(() => {
    const box = body.current
    if (!box) return
    if (chosen) {
      box.scrollTop = 0
      box.querySelector<HTMLElement>('[data-autofocus]')?.focus({ preventScroll: true })
    } else if (left.current) {
      box.scrollTop = left.current.top
      box.querySelector<HTMLElement>(`[data-widget="${left.current.id}"]`)?.focus({ preventScroll: true })
    }
  }, [chosen])

  const def = chosen && widgetDef(chosen)
  const sizes = chosen ? sizesOn(chosen, props.grid.columns) : []
  const start = def ? Math.max(0, sizes.indexOf(def.start)) : 0
  const inView = size ?? sizes[start]
  return (
    <Drawer
      title={def ? def.name : 'Add Widget'}
      variant={phone ? 'bottom' : 'modal'}
      className="dash-gallery"
      description={def ? def.text : undefined}
      back={chosen ? { label: 'All Widgets', onBack: () => setChosen(null) } : undefined}
      bodyRef={body}
      footer={chosen && inView ? (
        <button type="button" className="btn primary dash-gallery-add" onClick={() => props.onAdd(chosen, inView)}><AddIcon />Add Widget</button>
      ) : undefined}
      // Escape and the backdrop go back one step, as the arrow does.
      onClose={chosen ? () => setChosen(null) : props.onClose}
    >
      {chosen && def ? (
        <PreviewData key={chosen}>
          {phone && <p className="dash-gallery-text">{def.text}</p>}
          <Sizes {...props} id={chosen} sizes={sizes} at={inView ? sizes.indexOf(inView) : start} onAt={(n) => setSize(sizes[n]!)} />
        </PreviewData>
      ) : (
        <Choices {...props} find={find} onFind={setFind} onChoose={choose} />
      )}
    </Drawer>
  )
}

const matches = (id: WidgetId, find: string) => {
  const { name, text } = widgetDef(id)
  return find.trim().toLowerCase().split(/\s+/).every((word) => `${name} ${text}`.toLowerCase().includes(word))
}

/** The first step: every widget, in groups. A card is one button. The figures are short rows, so they do not bury the rest. */
function Choices({ acquisition, present, canAdd, find, onFind, onChoose }: GalleryProps & { find: string; onFind: (find: string) => void; onChoose: (id: WidgetId) => void }) {
  const ids = WIDGET_IDS.filter((id) => (acquisition || !widgetDef(id).acquisition) && matches(id, find))
  return (
    <>
      <TextInput type="search" className="dash-gallery-find" aria-label="Search Widgets" placeholder="Search Widgets" value={find} onChange={(e) => onFind(e.target.value)} />
      <p className="dash-sr" role="status">{find.trim() ? `${ids.length} ${ids.length === 1 ? 'widget' : 'widgets'}` : ''}</p>
      {ids.length === 0 && <p className="chart-empty">No widget matches “{find.trim()}”.</p>}
      {GROUPS.map((group) => {
        const mine = ids.filter((id) => widgetDef(id).group === group)
        if (mine.length === 0) return null
        const item = (id: WidgetId) => <Choice key={id} id={id} present={present.has(id)} free={canAdd(id)} onChoose={() => onChoose(id)} />
        return (
          <section key={group} className="dash-gallery-group" aria-label={GROUP_LABEL[group]}>
            <h2>{GROUP_LABEL[group]}</h2>
            {mine.some((id) => !isFigure(id)) && <ul className="dash-gallery-cards">{mine.filter((id) => !isFigure(id)).map(item)}</ul>}
            {mine.some(isFigure) && <ul className="dash-gallery-figures">{mine.filter(isFigure).map(item)}</ul>}
          </section>
        )
      })}
    </>
  )
}

function Choice({ id, present, free, onChoose }: { id: WidgetId; present: boolean; free: boolean; onChoose: () => void }) {
  const { name, text, icon: Icon, start } = widgetDef(id)
  const figure = isFigure(id)
  return (
    <li>
      <Surface
        as="button" variant="tile" className="dash-gallery-item" data-figure={figure || undefined} data-widget={id}
        aria-disabled={!free} onClick={() => { if (free) onChoose() }}
      >
        {!figure && <span className="dash-gallery-sketch"><SketchOf id={id} size={start} /></span>}
        <span className="dash-gallery-name"><Icon />{name}</span>
        <span className={figure ? 'dash-sr' : 'dash-gallery-about'}>{text}</span>
        {present && <span className="dash-gallery-present"><CheckIcon /><span className={figure ? 'dash-sr' : undefined}>On the Dashboard</span></span>}
      </Surface>
    </li>
  )
}

/** The room that the previews of the second step get: the width of the track, and a height that leaves the button in view. */
function useStage() {
  const ref = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState({ width: 640, height: 360 })
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const read = () => setRoom({ width: el.clientWidth || 640, height: Math.max(200, Math.min(380, window.innerHeight * 0.45)) })
    read()
    if (typeof ResizeObserver === 'undefined') return
    const size = new ResizeObserver(read)
    size.observe(el)
    return () => size.disconnect()
  }, [])
  return { ref, room }
}

const rowHeight = () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--widget-row')) || 160

/** The second step: the widget at each of its sizes, in the proportions it has on the page. All sizes have one scale, so a
    person sees which one is larger; only a full row that is wider than the dialog is drawn smaller still. */
function Sizes({ id, sizes, at, onAt, grid, data, attention }: Pick<GalleryProps, 'grid' | 'data' | 'attention'> & { id: WidgetId; sizes: readonly WidgetSize[]; at: number; onAt: (at: number) => void }) {
  const { ref, room } = useStage()
  const row = rowHeight()
  const boxes = sizes.map((size) => cellSizeOf({ id, size }, grid, row))
  const fit = ({ width, height }: { width: number; height: number }) => Math.min(1, (room.width * 0.82) / width, room.height / height)
  const common = Math.min(...boxes.filter((_, i) => sizes[i] !== 'wide' || sizes.length === 1).map(fit))
  return (
    <div ref={ref} className="dash-gallery-sizes">
      <SizeCarousel
        width={room.width}
        label={`Sizes of ${widgetDef(id).name}`}
        at={at}
        onAt={onAt}
        pages={sizes.map((size, i) => ({
          key: size,
          name: SIZE_LABEL[size],
          content: <WidgetPreview id={id} size={size} grid={grid} row={row} scale={Math.min(common, fit(boxes[i]!))} data={data} attention={attention} />,
        }))}
      />
    </div>
  )
}
