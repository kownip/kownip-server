import { Segmented, useStored } from '@kow/shared'
import { BOTTOM_BAR } from '../storageKeys'

/** How wide the bottom bar is on a touch tablet. */
export function BottomBarSetting() {
  const [bar, setBar] = useStored(BOTTOM_BAR)
  return (
    <Segmented label="Bottom bar" options={['Compact', 'Full width']} value={bar === 'full' ? 'Full width' : 'Compact'}
      onChange={(label) => setBar(label === 'Full width' ? 'full' : 'compact')} />
  )
}
