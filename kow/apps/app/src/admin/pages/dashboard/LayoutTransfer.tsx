import { useState } from 'react'
import { Drawer, useAcquisition, useToast } from '@kow/shared'
import { MAX_WIDGETS, type SavedWidget } from '../../../portalPrefs'
import { ExportText, ImportText } from '../../components/FileText'
import { SIZE_LABEL } from './catalog'
import { pack, shownList, spanOf, withKeys } from './layout'
import { MAX_LAYOUT_BYTES, layoutFile, readLayoutFile, type LayoutReading } from './layoutFile'
import { SketchOf } from './Sketch'
import { nameOf } from './WidgetGrid'

/** The layout on the page as a text to copy or save. */
export function ShareLayout({ list, onClose }: { list: readonly SavedWidget[]; onClose: () => void }) {
  const toast = useToast()
  return (
    <ExportText
      title="Share this layout"
      name="the layout"
      fileName="kownip-dashboard.json"
      text={layoutFile(list)}
      note="Anyone with kownip can use this on their Dashboard. It holds only the widgets, their sizes and ranges: nothing about you, your server or your libraries."
      onClose={onClose}
      onCopied={toast}
    />
  )
}

/** A short layout, for the empty box. */
const EXAMPLE = layoutFile([{ id: 'egress', size: 'large', option: '7d' }, { id: 'users', size: 'large' }])

/** A layout from somebody else: the text, then what it looks like here. `onUse` gets the widgets; nothing is saved. */
export function UseLayout({ columns, onUse, onClose }: { columns: number; onUse: (widgets: SavedWidget[]) => void; onClose: () => void }) {
  const [text, setText] = useState('')
  const [error, setError] = useState<string>()
  const [reading, setReading] = useState<LayoutReading>()
  const read = (from: string) => {
    const result = readLayoutFile(from)
    if (typeof result === 'string') setError(result)
    else setReading(result)
  }
  if (!reading) {
    return (
      <ImportText
        title="Use a shared layout"
        note={`Paste the text of a layout, or choose its file. You see it before anything changes. A layout holds at most ${MAX_WIDGETS} widgets.`}
        example={EXAMPLE}
        text={text}
        maxBytes={MAX_LAYOUT_BYTES}
        tooLarge="This file is too large for a Dashboard layout."
        error={error}
        onText={(next) => { setText(next); setError(undefined) }}
        onError={setError}
        onRead={read}
        onClose={onClose}
      />
    )
  }
  const none = reading.widgets.length === 0
  return (
    <Drawer
      title="Use a shared layout"
      onClose={onClose}
      variant="modal"
      className="rule-transfer"
      back={{ label: 'Back to the text', onBack: () => setReading(undefined) }}
      footer={
        <>
          <button className="btn" type="button" onClick={onClose}>Cancel</button>
          {!none && <button className="btn primary" type="button" data-autofocus="" onClick={() => onUse(reading.widgets)}>Use this layout</button>}
        </>
      }
    >
      <div className="rule-review">
        <p className="drawer-note" role="status">
          {none ? 'There is no widget in it to use.' : 'It takes the place of your widgets in edit mode. Nothing is saved until you select Done there.'}
        </p>
        {reading.notes.length > 0 && <ul className="rule-notes" aria-label="What is different here">{reading.notes.map((note) => <li key={note}>{note}</li>)}</ul>}
        {!none && <Preview widgets={reading.widgets} columns={columns} />}
      </div>
    </Drawer>
  )
}

/** The layout in sketches, packed as the page packs it. The widgets of requests and downloads are not in it while this
    server does not use them, as on the page. */
function Preview({ widgets, columns }: { widgets: readonly SavedWidget[]; columns: number }) {
  const acquisition = useAcquisition()
  const items = shownList(withKeys(widgets), acquisition)
  const hidden = widgets.length - items.length
  const cells = pack(items.map((w) => spanOf(w, columns)), columns)
  return (
    <>
      {hidden > 0 && <p className="drawer-note">{hidden === 1 ? '1 widget for requests or downloads stays' : `${hidden} widgets for requests or downloads stay`} hidden, because this server does not find new media.</p>}
      <ul className="dash-layout-sketch" data-columns={columns} aria-label="The layout">
        {items.map((w, i) => {
          const { x, y, w: across, h: down } = cells[i]!
          return (
            <li key={w.key} title={nameOf(w)} style={{ gridColumn: `${x + 1} / span ${across}`, gridRow: `${y + 1} / span ${down}` }}>
              <SketchOf id={w.id} size={w.size} columns={columns} />
              <span className="dash-sr">{nameOf(w)}, {SIZE_LABEL[w.size]}</span>
            </li>
          )
        })}
      </ul>
    </>
  )
}
