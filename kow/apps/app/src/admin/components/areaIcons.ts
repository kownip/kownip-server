import type { ComponentType } from 'react'
import {
  ApiDocsIcon, LinkIcon, LogsIcon, MetadataIcon, NameTagIcon, NextEpisodeIcon, PulseIcon, SettingsIcon, WrenchIcon, type IconProps,
} from '@kow/shared'
import type { SettingArea } from '../pages/settingsModel'

/** The icon of a settings tab: in the side rail, and on a phone in a folder with more than three tabs. */
export const AREA_ICONS: Partial<Record<SettingArea, ComponentType<IconProps>>> = {
  defaults: SettingsIcon, metadata: MetadataIcon, segments: NextEpisodeIcon, naming: NameTagIcon, sharing: LinkIcon,
  general: SettingsIcon, logs: LogsIcon, diagnostics: PulseIcon, api: ApiDocsIcon, maintenance: WrenchIcon,
}
