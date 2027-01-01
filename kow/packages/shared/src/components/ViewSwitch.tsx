import { useRef, useState, type ReactNode } from 'react'
import { Segmented } from './Fields'
import { ViewBandsIcon, ViewCardsIcon, ViewListIcon, ViewShelvesIcon, ViewTableIcon } from '../icons'

export type ViewKind = 'list' | 'cards' | 'table' | 'bands' | 'wall' | 'shelves'

const LABELS: Record<ViewKind, string> = { list: 'List', cards: 'Cards', table: 'Table', bands: 'Bands', wall: 'Wall', shelves: 'Shelves' }
const ICONS: Record<ViewKind, ReactNode> = {
  list: <ViewListIcon />, cards: <ViewCardsIcon />, table: <ViewTableIcon />,
  bands: <ViewBandsIcon />, wall: <ViewCardsIcon />, shelves: <ViewShelvesIcon />,
}

/** The switch between the ways to show the same items: a `Segmented` capsule of icons. The search page, the episodes of
    a series, the release rules and Discover use it; each keeps its own choice.

    Another view means a render of the whole list, which can hold the page for longer than the glass takes to fade in. So the switch
    shows the choice first, and `onChange` runs after that frame is painted (also when the switch is gone
    by then, so that no choice is lost). */
export function ViewSwitch<V extends ViewKind>({ label, views, value, onChange }: { label: string; views: readonly V[]; value: V; onChange: (view: V) => void }) {
  /** The view that was chosen and is not yet reported. */
  const [picked, setPicked] = useState<V>()
  const pending = useRef<{ frame: number; timer?: number }>(undefined)
  const cancel = () => {
    if (!pending.current) return
    cancelAnimationFrame(pending.current.frame)
    window.clearTimeout(pending.current.timer)
    pending.current = undefined
  }
  const choose = (view: V) => {
    cancel()
    setPicked(view)
    const wait: { frame: number; timer?: number } = {
      // The frame's callback runs before the paint, and the timer after it.
      frame: requestAnimationFrame(() => {
        wait.timer = window.setTimeout(() => {
          pending.current = undefined
          setPicked(undefined)
          onChange(view)
        })
      }),
    }
    pending.current = wait
  }
  return <Segmented label={label} options={[...views]} labels={LABELS} icons={ICONS} value={picked ?? value} onChange={(v) => choose(v as V)} />
}
