// The "Stop monitoring" box of an episode file delete. A monitored episode with no file is missing, so search downloads
// it again: the box is on, and moss stops monitoring it in the delete itself.
import { Checkbox } from '@kow/shared'

export function StopMonitoring({ checked, onChange }: { checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="tdf-checks">
      <Checkbox label="Stop monitoring" checked={checked} onChange={(e) => onChange(e.currentTarget.checked)} />
      <span className="tdf-hint">{checked
        ? 'Episodes with no file left are not downloaded again.'
        : 'Episodes with no file left can be downloaded again.'}</span>
    </div>
  )
}
