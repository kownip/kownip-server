import { ChevronIcon, Menu, RefreshIcon, type MenuEntry } from '@kow/shared'
import { usePrefs, type RefreshSeconds } from '../../prefs'

const CHOICES: { label: string; value: RefreshSeconds }[] = [
  { label: '5 s', value: 5 },
  { label: '15 s', value: 15 },
  { label: '60 s', value: 60 },
  { label: 'Off', value: 0 },
]

/** One pill of two buttons: Refresh reads the page again now, and the menu beside it says how often the dashboard and
    the admin lists ask kownip for changes by themselves. The choice follows the user and saves at once. */
export function RefreshControl({ onRefresh, busy, label }: { onRefresh: () => void; busy: boolean; label: string }) {
  const [prefs, setPrefs] = usePrefs()
  const chosen = CHOICES.find((choice) => choice.value === prefs.refreshSeconds)!
  const items: MenuEntry[] = [
    { group: 'Refresh lists and the dashboard every' },
    ...CHOICES.map((choice) => ({ label: choice.label, checked: choice === chosen, onSelect: () => setPrefs({ refreshSeconds: choice.value }) })),
  ]
  return (
    <div className="dash-refresh" role="group" aria-label="Refresh">
      <button type="button" className="btn dash-refresh-now" onClick={onRefresh} disabled={busy} aria-busy={busy}>
        <RefreshIcon />{label}
      </button>
      <Menu label="Refresh Interval" triggerLabel={`Refresh Interval: ${chosen.label}`} triggerTitle="Refresh Interval" triggerClassName="btn dash-refresh-every" selection="single" items={items}>
        {chosen.label}<ChevronIcon />
      </Menu>
    </div>
  )
}
