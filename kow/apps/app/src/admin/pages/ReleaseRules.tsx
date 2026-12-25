/* The rules kownip uses to pick a release: Profiles, Formats and Quality, three pages of Requests (`/requests/<page>`)
   under one tab strip. */
import { PageHeader, usePhone } from '@kow/shared'
import { LineTabs, lineTabIds } from '../components/LineTabs'
import { REQUESTS_PATH, REQUESTS_SETTINGS, RULE_VIEWS, rulePath, type RuleView } from '../components/navItems'
import { pageLead } from '../components/PageLead'
import { SectionGear, SectionNav } from '../components/SectionNav'
import { SettingsToggle } from '../components/SettingsToggle'
import { useNavigate } from '../router'
import { FormatsPanel } from './release/FormatsPanel'
import { ProfilesPanel } from './release/ProfilesPanel'
import { QualityPanel } from './release/QualityPanel'
import './pages.css'
import './Acquisition.css'

/** The titles are Sonarr's names for the pages. */
const PAGES = {
  profiles: { title: 'Quality Profiles', Panel: ProfilesPanel },
  formats: { title: 'Custom Formats', Panel: FormatsPanel },
  quality: { title: 'Quality Definitions', Panel: QualityPanel },
} as const

const TABS = RULE_VIEWS.map(({ id, label }) => ({ id, label }))

export function ReleaseRules({ view }: { view: RuleView }) {
  // The rail is a bottom bar: SectionNav lists the pages.
  const bar = usePhone()
  const navigate = useNavigate()
  const { title, Panel } = PAGES[view]
  const ids = lineTabIds('rules', view)
  return (
    <div className="list-page page-head acquisition-page">
      <PageHeader
        title={title}
        {...pageLead(`requests.${view}`)}
        actions={<SettingsToggle open={false} page={REQUESTS_PATH} settings={REQUESTS_SETTINGS} title="Requests settings" />}
        phoneActions={<SectionGear page={REQUESTS_PATH} />}
      />
      <SectionNav page={REQUESTS_PATH} />
      {!bar && <LineTabs label="Release rules" prefix="rules" tabs={TABS} value={view} onChange={(id) => navigate(rulePath(id as RuleView), { replace: true })} />}
      <div key={view} role="tabpanel" id={ids.panel} aria-labelledby={bar ? undefined : ids.tab} aria-label={bar ? title : undefined} className="acq-view">
        <Panel />
      </div>
    </div>
  )
}
