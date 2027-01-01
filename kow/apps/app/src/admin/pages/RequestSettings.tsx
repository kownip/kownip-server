/* The Requests settings page (`/requests/settings`): approval and the defaults a request uses. One page, without tabs. */
import { PageHeader } from '@kow/shared'
import { REQUESTS_PATH, REQUESTS_SETTINGS } from '../components/navItems'
import { pageLead } from '../components/PageLead'
import { SectionGear } from '../components/SectionNav'
import { SettingsToggle } from '../components/SettingsToggle'
import { RequestSettingsPanel } from './acquisition/RequestSettingsPanel'
import './pages.css'
import './Settings.css'

export function RequestSettings() {
  const toggle = <SettingsToggle open page={REQUESTS_PATH} settings={REQUESTS_SETTINGS} title="Requests Settings" />
  return (
    <div className="list-page page-head settings-page kow-set-page">
      <PageHeader title="Requests" {...pageLead('requests.settings')} actions={toggle} phoneActions={<SectionGear page={REQUESTS_PATH} />} />
      <div className="kow-set-area"><RequestSettingsPanel /></div>
    </div>
  )
}
