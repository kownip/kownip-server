import { useState, type KeyboardEvent, type ReactNode } from 'react'
import { usePhoneLayout } from '../hooks/usePhoneLayout'
import { Chips } from './Chips'
import { FolderTabs, folderFits } from './FolderTabs'
import { Tabs, tabPanelId, type TabItem } from './Tabs'
import { scrollBehavior } from '../motion/reducedMotion'
import './SettingsTabs.css'

/** A tab of a settings page. A tab with `sub` has no body of its own: its sub tabs choose what shows. */
export interface SettingsTabItem extends TabItem { sub?: TabItem[] }

/** Continue out of a tab bar at its edges, or down into the open tab's body. Arrow Left at the first tab goes to the
    current item of the side rail; Arrow Right at the last main tab goes on to the sub tabs; Arrow Down goes to the
    control in the tab panel nearest under the tab. */
function navigateFromTabs(event: KeyboardEvent<HTMLDivElement>) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.nativeEvent.isComposing) return
  const tab = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>('[role="tab"]') : null
  if (!tab || !['ArrowLeft', 'ArrowRight', 'ArrowDown'].includes(event.key)) return
  const bar = event.currentTarget
  const visible = (el: HTMLElement) => !el.closest('[inert], [hidden], [aria-hidden="true"]') && el.getClientRects().length > 0
  let next: HTMLElement | undefined
  if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    // The row of chips can sit in a layer outside the bar while it is stuck (Chips), so the tabs are looked up by the
    // tab lists the bar names.
    const lists = Array.from(bar.querySelectorAll<HTMLElement>('[role="tablist"]'))
    const own = tab.closest<HTMLElement>('[role="tablist"]')
    if (own && !lists.includes(own)) lists.push(own)
    const tabs = lists.flatMap((list) => Array.from(list.querySelectorAll<HTMLElement>('[role="tab"]'))).filter(visible)
    const index = tabs.indexOf(tab)
    next = tabs[index + (event.key === 'ArrowLeft' ? -1 : 1)]
    if (!next && event.key === 'ArrowLeft') next = bar.closest('.app')?.querySelector<HTMLElement>('.side-rail a[data-to][aria-current="page"]') ?? undefined
  } else {
    const page = bar.closest('.canvas') ?? document
    const x = tab.getBoundingClientRect().left + tab.getBoundingClientRect().width / 2
    next = Array.from(page.querySelectorAll<HTMLElement>('[role="tabpanel"] button:not(:disabled), [role="tabpanel"] input:not(:disabled), [role="tabpanel"] select:not(:disabled), [role="tabpanel"] a[href], [role="tabpanel"] [tabindex="0"]'))
      .filter(visible)
      .sort((a, b) => {
        const ar = a.getBoundingClientRect(), br = b.getBoundingClientRect()
        return ar.top - br.top || Math.abs((ar.left + ar.right) / 2 - x) - Math.abs((br.left + br.right) / 2 - x)
      })[0]
  }
  if (!next) return
  event.preventDefault()
  next.focus({ preventScroll: true })
  next.scrollIntoView?.({ behavior: scrollBehavior(), block: 'nearest', inline: 'nearest' })
}

/** The tab bar of a settings page. It is controlled: the page keeps the open tab (in the address, see useQueryTabs, or
    in its route) and gives it as `tab` and `sub`; `onChange(tab, sub)` asks for another (`sub` is undefined when a main
    tab is chosen: the page opens that tab's first sub tab).
    - Arrow keys move the focus along the tabs and do not choose; Enter or Space chooses. See navigateFromTabs for the
      keys at the edges.
    - Holding the pointer down and dragging over the tabs previews what is under it before anything is chosen; letting go
      chooses it. `onPreview` hears the previewed tab and sub tab (both undefined when the drag ends).
    - `children` draws the body for a tab panel id: the previewed tab or sub tab, else the chosen one. A sub tab's body
      sits in its main tab's panel. Pages put a SettingsArea in it, so the body fades between tabs. Without `children`
      the page draws the tab panel itself.
    - One tab with no sub tabs and no `end`: no bar, only the panel.
    - `end` sits at the far right of the bar (a page's own button).
    Wide screen: one strip; a tab with sub tabs opens a second slider in the same strip, after a divider, and the strip
    widens to make room. Phone: with sub tabs, the main tabs share the width and the open tab's sub tabs are a row of
    chips under them; with none, the open tab and its body are one folder shape (FolderTabs), or the tabs are
    a row of chips when they do not fit in a folder (folderFits) or the page gives an `end` or no `children`. */
export function SettingsTabs({ label, tabs, tab, sub, onChange, onPreview, end, children }: {
  label: string
  tabs: SettingsTabItem[]
  tab: string
  sub?: string
  onChange: (tab: string, sub?: string) => void
  onPreview?: (tab: string | undefined, sub: string | undefined) => void
  end?: ReactNode
  children?: (panel: string) => ReactNode
}) {
  const phone = usePhoneLayout()
  const open = tabs.find((t) => t.id === tab) ?? tabs[0]!
  const [over, setOver] = useState<string>()
  const [overSub, setOverSub] = useState<string>()
  const shown = (over ? tabs.find((t) => t.id === over) : undefined) ?? open
  const subs = shown.sub
  // What the slider rests on is what was chosen, not what is previewed: releasing on the previewed tab must still read as a change.
  const rest = subs?.find((t) => t.id === (shown === open ? sub : undefined)) ?? subs?.[0]
  const panel = (subs?.find((t) => t.id === overSub && shown === open) ?? rest ?? shown).id
  // The sub slider stays drawn while the strip narrows, so it can slide shut instead of vanishing.
  const [last, setLast] = useState(subs && { owner: shown.label, tabs: subs })
  if (subs && subs !== last?.tabs) setLast({ owner: shown.label, tabs: subs })
  const [settled, setSettled] = useState(false)
  const twoLevels = tabs.some((t) => t.sub)

  const previewTab = (id: string | undefined) => { setOver(id); onPreview?.(id, undefined) }
  const previewSub = (id: string | undefined) => { setOverSub(id); onPreview?.(id ? open.id : undefined, id) }
  const chooseTab = (id: string) => onChange(id)
  const chooseSub = (id: string) => onChange(open.id, id)
  const main = { label, tabs: tabs.map((t) => ({ id: t.id, label: t.label, icon: t.icon, count: t.count })), value: open.id }

  // One tab with no sub tabs and no `end`: nothing to choose, so no bar.
  if (tabs.length === 1 && !open.sub && !end) return <div className="kow-set-tabs">{children?.(tabs[0]!.id)}</div>

  if (phone && !twoLevels && !end && children && folderFits(tabs)) {
    return (
      <div className="kow-set-tabs">
        <FolderTabs {...main} onChange={chooseTab} onKeyDown={navigateFromTabs}>{children(open.id)}</FolderTabs>
      </div>
    )
  }

  let bar: ReactNode
  if (phone && !twoLevels) {
    bar = <Chips sticky {...main} onChange={chooseTab} />
  } else if (phone) {
    bar = (
      <>
        <Tabs {...main} onChange={chooseTab} onPreview={previewTab} />
        {subs && rest && <Chips sticky label={`${shown.label} pages`} tabs={subs} value={rest.id} onChange={chooseSub} />}
      </>
    )
  } else if (!twoLevels) {
    bar = <Tabs {...main} onChange={chooseTab} onPreview={previewTab} />
  } else {
    bar = (
      <div className="kow-set-tabstrip" data-material={last ? 'control' : undefined} data-open={subs ? '' : undefined} data-settled={subs && settled ? '' : undefined}>
        <Tabs {...main} onChange={chooseTab} onPreview={previewTab} bare={!!last} />
        {last && (
          <div className="kow-set-tabstrip-sub" inert={!subs} onTransitionEnd={(e) => { if (e.target === e.currentTarget) setSettled(!!subs) }}>
            <div className="kow-set-tabstrip-in" onTransitionStart={() => setSettled(false)}>
              <span className="kow-set-tabstrip-div" aria-hidden="true" />
              <Tabs label={`${last.owner} pages`} tabs={last.tabs} value={rest?.id ?? last.tabs[0]!.id} onChange={chooseSub} onPreview={previewSub} bare />
            </div>
          </div>
        )}
      </div>
    )
  }

  const body = children?.(panel)
  // The bar and the body are one block: on a phone the bar steps aside so its chips can stick (Chips), and in a page laid out
  // as a grid its parts would otherwise each be a grid item, with the grid's gap between them and the chips' width
  // setting the column's.
  return (
    <div className="kow-set-tabs">
      <div className="kow-set-tabbar" role="presentation" data-phone={phone || undefined} data-levels={twoLevels ? 2 : 1} onKeyDown={navigateFromTabs}>
        {bar}
        {end && <div className="kow-set-tabbar-end">{end}</div>}
      </div>
      {children && (open.sub ? (
        <div role="tabpanel" id={tabPanelId(open.id)} aria-labelledby={`tab-${open.id}`}>{body}</div>
      ) : body)}
    </div>
  )
}
