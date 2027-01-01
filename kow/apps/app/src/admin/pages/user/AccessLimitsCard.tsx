import { Link } from '../../router'
import { PLAYBACK_SETTINGS } from '../../components/navItems'
import { Card } from '../insights/InsightsParts'

export function AccessLimitsCard() {
  return (
    <Card title="Limits">
      <p className="acc-text">
        kownip has no limits for one user on streams, quality or downloads. Playback limits are set for the whole server in{' '}
        <Link to={`${PLAYBACK_SETTINGS}/transcoding`}>Playback Settings</Link>.
      </p>
    </Card>
  )
}
