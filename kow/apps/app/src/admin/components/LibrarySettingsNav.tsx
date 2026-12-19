import { AREAS, LIBRARY_AREAS } from '../pages/settingsModel'
import { AREA_ICONS } from './areaIcons'
import { LIBRARY_PATH, LIBRARY_SETTINGS } from './navItems'
import { SettingsNav } from './SettingsNav'

/** The tabs of the Library settings view, listed under Library in the side rail while you are on Library. */
export function LibrarySettingsNav() {
  const tabs = AREAS.filter((area) => LIBRARY_AREAS.includes(area.id)).map((a) => ({ id: a.id, label: a.title, icon: AREA_ICONS[a.id] }))
  return <SettingsNav page={LIBRARY_PATH} settings={LIBRARY_SETTINGS} tabs={tabs} />
}
