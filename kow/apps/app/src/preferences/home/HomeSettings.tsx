// The switch of Layout > Home. Home reads the same value (home/layout.ts).
import { Switch } from '@kow/shared'
import { useHomeLayout } from '../../home/layout'

export function HeroBannerSwitch() {
  const [{ known, heroBanner }, change] = useHomeLayout()
  return <Switch label="Hero Banner" checked={heroBanner} disabled={!known} onChange={(on) => change(() => ({ heroBanner: on }))} />
}
