/* The Downloads settings page (`/download/settings`): the limits on a release and the delay before a download. One page,
   without tabs. */
import { PageHeader } from '@kow/shared'
import { DOWNLOAD_PATH, DOWNLOAD_SETTINGS } from '../components/navItems'
import { pageLead } from '../components/PageLead'
import { SectionGear } from '../components/SectionNav'
import { SettingsToggle } from '../components/SettingsToggle'
import { DownloadSettingsPanel } from './acquisition/DownloadSettingsPanel'
import './pages.css'
import './Settings.css'

export function DownloadSettings() {
  return (
    <div className="list-page page-head settings-page kow-set-page">
      <PageHeader
        title="Downloads"
        {...pageLead('download.settings')}
        actions={<SettingsToggle open page={DOWNLOAD_PATH} settings={DOWNLOAD_SETTINGS} title="Downloads Settings" />}
        phoneActions={<SectionGear page={DOWNLOAD_PATH} />}
      />
      <div className="kow-set-area"><DownloadSettingsPanel /></div>
    </div>
  )
}
