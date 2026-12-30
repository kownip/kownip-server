import { Segmented, Switch, useStored } from '@kow/shared'
import { MAX_PAGES, useBarPages } from '../phone/barPages'
import { BOTTOM_BAR, type BarPage } from '../storageKeys'

/** How wide the bottom bar is on a touch tablet. */
export function BottomBarSetting() {
  const [bar, setBar] = useStored(BOTTOM_BAR)
  return (
    <Segmented label="Bottom bar" options={['Compact', 'Full width']} value={bar === 'full' ? 'Full width' : 'Compact'}
      onChange={(label) => setBar(label === 'Full width' ? 'full' : 'compact')} />
  )
}

/** Whether a page has a tab in the phone's bottom bar. A full bar takes no more, and the last page stays. */
export function BarPageSwitch({ page, name }: { page: BarPage; name: string }) {
  const { inBar, setInBar } = useBarPages()
  const on = inBar.includes(page)
  return (
    <Switch label={`${name} in the bottom bar`} checked={on} disabled={on ? inBar.length === 1 : inBar.length >= MAX_PAGES}
      onChange={(next) => setInBar(next ? [...inBar, page] : inBar.filter((p) => p !== page))} />
  )
}
