import { Fragment } from 'react'
import { useSearchParams } from 'react-router'
import {
  MarkedText, Segmented, SettingsArea, SettingsGroup, SettingsRow, SettingsSection, SettingsTabs, Spotlight, Switch,
  useQueryTabs, useSettingSpotlight,
} from '@kow/shared'
import type { Row, Tab } from './plan'

function Control({ row }: { row: Row }) {
  if ('control' in row) return row.control
  // A planned row: drawn at its default, switched off, so it can be seen but not used.
  if (row.kind === 'switch') return <Switch label={row.name} checked={row.value} disabled onChange={() => undefined} />
  return <Segmented label={row.name} options={row.options} value={row.value} disabled onChange={() => undefined} />
}

function PlanRow({ row }: { row: Row }) {
  const planned = !('control' in row)
  const note = 'control' in row && row.note
  return (
    <SettingsRow
      id={row.id}
      name={row.name}
      desc={<MarkedText text={row.desc} />}
      tag={planned ? 'Coming soon' : undefined}
      tone={planned ? 'planned' : undefined}
      extra={(note || row.preview || row.below) && <>{note}{row.preview}{row.below}</>}
    >
      <Control row={row} />
    </SettingsRow>
  )
}

/** A link from search names a row of this tab (`?setting=sub-style`): it scrolls into view and a Spotlight points at it. */
function RowSpot({ row }: { row: Row }) {
  const { find, close } = useSettingSpotlight(row.id)
  return <Spotlight target={find} label={`Setting: ${row.name}`} title={row.name} mark onClose={close}><MarkedText text={row.desc} /></Spotlight>
}

/** One tab of settings as a settings section: a short note on the left saying what it is for, the settings on the
    right. Each group with an `about` is a section of its own below it. Draw it inside a SettingsArea. */
export function TabSection({ tab }: { tab: Tab }) {
  const Wrap = tab.Provider ?? Fragment
  const [params] = useSearchParams()
  const target = params.get('setting')
  const lit = tab.groups.flatMap((g) => g.rows).find((r) => r.id === target)
  return (
    <Wrap>
      <SettingsSection title={tab.label} about={tab.about} lead={tab.lead}>
        {tab.groups.filter((g) => !g.about).map((group, i) => (
          <SettingsGroup key={group.title ?? i} title={group.title}>
            {group.demo && <li className="kow-set-row">{group.demo}</li>}
            {group.rows.map((row) => <PlanRow key={row.id} row={row} />)}
          </SettingsGroup>
        ))}
        {lit && <RowSpot row={lit} />}
      </SettingsSection>
      {tab.groups.filter((g) => g.about).map((group) => (
        <SettingsSection key={group.title} title={group.title} about={group.about}>
          <SettingsGroup>
            {group.demo && <li className="kow-set-row">{group.demo}</li>}
            {group.rows.map((row) => <PlanRow key={row.id} row={row} />)}
          </SettingsGroup>
        </SettingsSection>
      ))}
    </Wrap>
  )
}

/** Tabs along the top (the shared SettingsTabs), one settings section under them. The open tab is kept in the address
    (`?tab=subtitles`, and `?tab=home` for a flat tab; a sub tab adds `&sub=`), so a refresh or a shared link lands on it. */
export function PreferenceTabs({ label, tabs }: { label: string; tabs: Tab[] }) {
  const { tab, sub, onChange } = useQueryTabs('tab', 'sub')
  const byId = new Map(tabs.flatMap((t) => [t, ...(t.sub ?? [])]).map((t) => [t.id, t]))
  return (
    <SettingsTabs label={label} tabs={tabs} tab={tab ?? tabs[0]!.id} sub={sub ?? undefined} onChange={onChange}>
      {(panel) => <SettingsArea area={panel} tab={panel}>{(id) => <TabSection tab={byId.get(id) ?? tabs[0]!} />}</SettingsArea>}
    </SettingsTabs>
  )
}
