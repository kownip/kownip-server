// Layout > Bottom bar, in the phone layout only: which pages have a tab, their order, and on a touch tablet how wide the bar is.
import { Segmented, useStored } from '@kow/shared'
import { MAX_PAGES, useBarPages } from '../phone/barPages'
import { PAGE_TABS, TabName, barTabs } from '../phone/PhoneChrome'
import { BOTTOM_BAR, type BarPage } from '../storageKeys'
import { DrawnArt } from './preview/DrawnArt'
import { PreviewStage } from './preview/PreviewStage'
import { SortableList } from './SortableList'
import './BottomBar.css'

/** How wide the bottom bar is on a touch tablet. */
export function BottomBarWidth() {
  const [bar, setBar] = useStored(BOTTOM_BAR)
  return (
    <Segmented label="Bottom bar" options={['Compact', 'Full width']} value={bar === 'full' ? 'Full width' : 'Compact'}
      onChange={(label) => setBar(label === 'Full width' ? 'full' : 'compact')} />
  )
}

/** The bar as it is now, with Home open: the real one's markup and styles (PhoneTabs), over a drawn picture. */
export function BottomBarPreview() {
  const { inBar } = useBarPages()
  const [bar] = useStored(BOTTOM_BAR)
  const tabs = barTabs(inBar)
  return (
    <PreviewStage caption={`The bottom bar with ${tabs.map((tab) => tab.label).join(', ')}.`}>
      <div className="bb-art"><DrawnArt scene={3} /></div>
      <div className="ph-rail bb-bar" data-wide={bar === 'full' || undefined}>
        <div className="side-rail" data-material="side-rail">
          <ul className="side-rail-list">
            {tabs.map((tab) => <li key={tab.key}><a href={`#${tab.to}`} aria-current={tab.key === 'home' ? 'page' : undefined}>{tab.icon}<TabName tab={tab} /></a></li>)}
          </ul>
        </div>
      </div>
    </PreviewStage>
  )
}

export function BarPageCount() {
  const { inBar } = useBarPages()
  return <span className="bb-count">{inBar.length} of {MAX_PAGES}</span>
}

/** Every page in the person's order. The ticked ones have a tab. A full bar takes no more, and the last page stays. */
export function BarPageList() {
  const { available, inBar, setInBar, move, reset } = useBarPages()
  return (
    <SortableList
      label="Pages of the bottom bar"
      rows={available.map((page) => {
        const on = inBar.includes(page)
        const { label, icon } = PAGE_TABS[page]
        return { key: page, name: label, icon, pick: {
          label: `${label} in the bottom bar`, on, disabled: on ? inBar.length === 1 : inBar.length >= MAX_PAGES,
          onChange: (next) => setInBar(next ? [...inBar, page] : inBar.filter((one) => one !== page)),
        } }
      })}
      onPlace={(key, place) => move(key as BarPage, place(available.indexOf(key as BarPage)))}
      onReset={reset} reset="Reset" resetSaid="The bottom bar has its first pages and order."
    />
  )
}
