import { SettingsToggle } from './SettingsToggle'
import { LIBRARY_PATH, LIBRARY_SETTINGS } from './navItems'

/** The Settings button on the Library page's title row. */
export function LibrarySettingsToggle({ open }: { open: boolean }) {
  return <SettingsToggle open={open} page={LIBRARY_PATH} settings={LIBRARY_SETTINGS} title="Library Settings" />
}
