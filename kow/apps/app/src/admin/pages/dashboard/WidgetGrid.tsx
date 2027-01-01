import { memo, useId, useRef, type KeyboardEvent, type ReactNode, type RefObject } from 'react'
import { CloseIcon, Menu, MenuIcon, MoreIcon, type MenuEntry } from '@kow/shared'
import type { Dashboard as DashboardData } from '../../api/queries/jobs'
import { BODIES, type BodyProps } from './bodies'
import { SIZE_LABEL, widgetDef, type WidgetId, type WidgetSize } from './catalog'
import { CellSize } from './cell'
import { arrange, moveKey, sizesOn, spanOf, type Shown } from './layout'
import type { Attention } from './model'
import { SizeCells } from './Sketch'
import { useCutRows } from './useCutRows'
import { isMirrored, useWidgetDrag } from './useWidgetDrag'
import { swingOf, useWiggle } from './useWiggle'

/** The name of a widget on the page. One with a choice says it, so two of a kind have different names. */
export function nameOf({ id, option }: Shown): string {
  const { name, choice } = widgetDef(id)
  return choice && option ? `${name}, ${choice.titles[option]}` : name
}

/** What edit mode can do with the widgets. */
export interface GridEdit {
  /** `key` is the one that moved. By hand it is where the person put it; by a key or the menu the page may have to scroll. */
  onOrder: (key: string, order: string[], by: 'hand' | 'key') => void
  /** A new size, and the order of the page that makes room for it when it was pulled there. */
  onSize: (key: string, size: WidgetSize, order?: string[]) => void
  onRemove: (key: string) => void
}

/** The widgets on the grid. `edit` turns edit mode on: the widgets stop answering, and each one gets its controls. Press
    and hold on a widget opens edit mode (`onEdit`) with that widget in the hand. */
export function WidgetGrid({ ref, items, columns, data, attention, edit, covered, onOption, onEdit }: {
  ref: RefObject<HTMLUListElement | null>
  items: readonly Shown[]
  /** How many columns the grid has now. */
  columns: number
  data: DashboardData
  attention: Attention[]
  edit: GridEdit | undefined
  /** A dialog lies over the page. */
  covered: boolean
  onOption: (key: string, option: string) => void
  onEdit: () => void
}) {
  const keys = items.map((w) => w.key)
  const { drag, shown, order } = useWidgetDrag(ref, items, {
    editing: edit !== undefined,
    onHold: onEdit,
    onMove: (key, next) => edit?.onOrder(key, next, 'hand'),
    onSize: (key, size, next) => edit?.onSize(key, size, next),
  })
  useWiggle(ref, edit !== undefined && !drag && !covered, keys.join())
  const cells = edit && arrange(order, new Map(shown.map((w) => [w.key, spanOf(w, columns)])), columns)
  const help = useId()
  const gripKeys = (event: KeyboardEvent, key: string) => {
    const at = keys.indexOf(key)
    const to = { ArrowLeft: at - 1, ArrowUp: at - 1, ArrowRight: at + 1, ArrowDown: at + 1, Home: 0, End: keys.length - 1 }[event.key]
    if (to === undefined) return
    event.preventDefault()
    edit?.onOrder(key, moveKey(keys, key, to), 'key')
  }
  return (
    <>
      {edit && <p id={help} className="dash-sr">The arrow keys move it earlier or later.</p>}
      {/* Press and hold and the corner are shortcuts for the hand; the buttons of edit mode do the same. */}
      <ul ref={ref} className="dash-grid" aria-label="Widgets" data-editing={edit && ''} data-dragging={drag?.mode}>
        {shown.map((w, i) => {
          const held = drag?.key === w.key ? drag : undefined
          return (
            <Cell key={w.key} widget={w} held={held?.mode} order={drag ? order.indexOf(w.key) : undefined} still={edit !== undefined}
              mirrored={held ? held.mirrored : cells !== undefined && isMirrored(cells.get(w.key)!, columns)}
              controls={edit && (
                <CellControls
                  widget={w} at={i} count={items.length} columns={columns} help={help} edit={edit} sizing={held?.mode === 'size'}
                  onMove={(to) => edit.onOrder(w.key, moveKey(keys, w.key, to), 'key')}
                  onOption={(option) => onOption(w.key, option)}
                  onGripKey={(event) => gripKeys(event, w.key)}
                />
              )}
            >
              <WidgetBody id={w.id} name={w.key} size={w.size} option={w.option} onOption={onOption} data={data} attention={attention} />
            </Cell>
          )
        })}
      </ul>
    </>
  )
}

/** What a widget draws. It is drawn again only for its own data or size: a drag moves the cells and leaves their content. */
const WidgetBody = memo(function WidgetBody({ id, name, onOption, ...body }: Omit<BodyProps, 'onOption'> & { id: WidgetId; name: string; onOption: (key: string, option: string) => void }) {
  const Body = BODIES[id]
  return <Body {...body} onOption={(option) => onOption(name, option)} />
})

/** A cell of the grid. It stays where the grid puts it; `dash-lift` is the part that a person picks up. */
function Cell({ widget, held, order, still, mirrored, controls, children }: {
  widget: Shown
  held: 'move' | 'size' | undefined
  order: number | undefined
  still: boolean
  mirrored: boolean
  controls: ReactNode
  children: ReactNode
}) {
  const cell = useRef<HTMLLIElement>(null)
  useCutRows(cell)
  const swing = still ? swingOf(widget.key) : undefined
  return (
    <li ref={cell} className="dash-cell" {...cellData(widget)} data-held={held} data-mirrored={mirrored ? '' : undefined} style={{ ...swing, order }}>
      <div className="dash-lift">
        <div className="dash-cell-body" inert={still}>
          <CellSize value={widget.size}>{children}</CellSize>
        </div>
        {controls}
      </div>
    </li>
  )
}

/** What Dashboard.css reads to give a cell its columns and rows; `spanOf` says the same. */
export function cellData({ key, id, size }: Shown) {
  const { wideRows = 1, narrowRows = wideRows + 1 } = widgetDef(id)
  return { 'data-key': key, 'data-size': size, ...(size === 'wide' && { 'data-rows': wideRows, 'data-narrow-rows': narrowRows }) }
}

/** The controls of a widget in edit mode: the whole widget is a handle, its corner changes its size, and the buttons at its
    top do the same from the keyboard. A widget with one size has neither a corner nor a size button. */
function CellControls({ widget, at, count, columns, help, edit, sizing, onMove, onOption, onGripKey }: {
  widget: Shown
  at: number
  count: number
  columns: number
  help: string
  edit: GridEdit
  sizing: boolean
  onMove: (to: number) => void
  onOption: (option: string) => void
  onGripKey: (event: KeyboardEvent) => void
}) {
  const name = nameOf(widget)
  const { choice } = widgetDef(widget.id)
  const sizes = sizesOn(widget.id, columns, widget.size)
  const items: MenuEntry[] = [
    ...(choice ? [
      { group: choice.label },
      ...choice.options.map((o) => ({ key: `option-${o}`, label: choice.labels[o] ?? o, checked: o === widget.option, onSelect: () => onOption(o) })),
      'separator' as const,
    ] : []),
    { label: 'Move Earlier', disabled: at === 0, onSelect: () => onMove(at - 1) },
    { label: 'Move Later', disabled: at === count - 1, onSelect: () => onMove(at + 1) },
  ]
  return (
    <div className="dash-edit" role="group" aria-label={name}>
      <div className="dash-edit-cover" aria-hidden="true">
        {sizing && <span className="dash-edit-measure" data-material="menu">{SIZE_LABEL[widget.size]}</span>}
        {sizes.length > 1 && <span className="dash-edit-corner" title="Drag to change the size" />}
      </div>
      <div className="dash-edit-tools" data-material="menu">
        <button type="button" className="icon-btn dash-edit-grip" aria-label={`Move ${name}`} title="Drag to move" aria-describedby={help} onKeyDown={onGripKey}>
          <MenuIcon />
        </button>
        {sizes.length > 1 && (
          <Menu
            label={`Size of ${name}`} triggerLabel={`Size of ${name}: ${SIZE_LABEL[widget.size]}`} triggerTitle="Size" triggerClassName="icon-btn" selection="single"
            items={sizes.map((size) => ({ label: SIZE_LABEL[size], icon: <SizeCells id={widget.id} size={size} />, checked: size === widget.size, onSelect: () => edit.onSize(widget.key, size) }))}
          >
            <SizeCells id={widget.id} size={widget.size} />
          </Menu>
        )}
        <Menu label={`More for ${name}`} triggerLabel={`More for ${name}`} triggerTitle="More" triggerClassName="icon-btn" selection="single" items={items}>
          <MoreIcon />
        </Menu>
        <button type="button" className="icon-btn dash-edit-remove" aria-label={`Remove ${name}`} title="Remove" onClick={() => edit.onRemove(widget.key)}>
          <CloseIcon />
        </button>
      </div>
    </div>
  )
}

/** Puts the focus on an element as it appears. */
export const focusOnMount = (el: HTMLElement | null) => { el?.focus({ preventScroll: true }) }
