import { useAcquisition, usePhoneLayout } from '@kow/shared'
import { DEFAULT_PRIMARY, LIBRARY_PRIMARY, PHONE_PRIMARY } from '../components/navItems'

const PRIMARY = new Set(DEFAULT_PRIMARY)
const PLAIN = new Set(LIBRARY_PRIMARY)
const PHONE = new Set(PHONE_PRIMARY)

/** Which destinations get a tab in the tab bar: Dashboard alone in the phone layout, the four defaults otherwise. Fixed for
    now; this is the one place a per-user choice would plug in later, and the side rail, the tab bar and the More screen
    all read it here. */
export function useNavPrimary(): ReadonlySet<string> {
  const defaults = useAcquisition() ? PRIMARY : PLAIN
  return usePhoneLayout() ? PHONE : defaults
}
