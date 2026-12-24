// The controls of Layout > Home that work: Hero banner, Continue watching and Row order. Home reads the same values (home/layout.ts).
import { Segmented, Switch } from '@kow/shared'
import { useHomeLayout } from '../../home/layout'
import { useSaveFailed } from '../follow/failedSaves'
import './HomeSettings.css'

export function HeroBannerSwitch() {
  const [{ known, heroBanner }, change] = useHomeLayout()
  return <Switch label="Hero banner" checked={heroBanner} disabled={!known} onChange={(on) => change(() => ({ heroBanner: on }))} />
}

export function ContinueWatchingSwitch() {
  const [{ known, continueWatching }, change] = useHomeLayout()
  return <Switch label="Continue watching" checked={continueWatching} disabled={!known} onChange={(on) => change(() => ({ continueWatching: on }))} />
}

const ORDERS = { default: 'Default', custom: 'Custom' }

export function RowOrderChoice() {
  const [{ known, rowOrder }, change] = useHomeLayout()
  return <Segmented label="Row order" options={Object.keys(ORDERS)} labels={ORDERS} value={rowOrder} disabled={!known} onChange={(to) => change(() => ({ rowOrder: to as keyof typeof ORDERS }))} />
}

/** Says that the last change of the setting was not saved, and that the setting is back where it was. */
export function HomeSaveProblem({ fields }: { fields: string[] }) {
  return useSaveFailed('home', ...fields) && <p className="hs-problem" role="alert">Couldn’t save that change. The setting is back to what it was. Try again.</p>
}
