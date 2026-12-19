import type { ComponentType } from 'react'
import { AcquisitionIcon } from './AcquisitionIcon'
import { ApiDocsIcon } from './ApiDocsIcon'
import { AppsIcon } from './AppsIcon'
import { BugIcon } from './BugIcon'
import { DashboardIcon } from './DashboardIcon'
import { GlobeIcon } from './GlobeIcon'
import type { IconProps } from './Icon'
import { HistoryIcon } from './HistoryIcon'
import { InsightsIcon } from './InsightsIcon'
import { InspectorIcon } from './InspectorIcon'
import { IssuesIcon } from './IssuesIcon'
import { JobsIcon } from './JobsIcon'
import { LibrariesIcon } from './LibrariesIcon'
import { LogsIcon } from './LogsIcon'
import { MoreIcon } from './MoreIcon'
import { PlayIcon } from './PlayIcon'
import { PolicyIcon } from './PolicyIcon'
import { ReleasesIcon } from './ReleasesIcon'
import { RequestsIcon } from './RequestsIcon'
import { SettingsIcon } from './SettingsIcon'
import { UsersIcon } from './UsersIcon'
import { VerifyIcon } from './VerifyIcon'

const NAV_ICONS = {
  dashboard: DashboardIcon,
  insights: InsightsIcon,
  history: HistoryIcon,
  libraries: LibrariesIcon,
  inspector: InspectorIcon,
  jobs: JobsIcon,
  policy: PolicyIcon,
  network: GlobeIcon,
  playback: PlayIcon,
  acquisition: AcquisitionIcon,
  requests: RequestsIcon,
  releases: ReleasesIcon,
  download: AcquisitionIcon,
  logs: LogsIcon,
  issues: IssuesIcon,
  bug: BugIcon,
  apidocs: ApiDocsIcon,
  more: MoreIcon,
  settings: SettingsIcon,
  users: UsersIcon,
  apps: AppsIcon,
  security: VerifyIcon,
} satisfies Record<string, ComponentType<IconProps>>

export type NavIconName = keyof typeof NAV_ICONS

/** A side rail destination's icon, chosen by name from navItems.ts. */
export function NavIcon({ name }: { name: NavIconName }) {
  const Glyph = NAV_ICONS[name]
  return <Glyph />
}
