// The phone's bottom bar: Home and More always, and between them one to three pages that the person chooses in Preferences. More lists
// every page, so a page without a tab is still one tap away.
import { useNavigate } from 'react-router'
import { revealFrom, useStored } from '@kow/shared'
import { useCalendarEnabled } from '../calendar/settings'
import { BAR_PAGES, BAR_CHOICES, type BarPage } from '../storageKeys'
import { useWatchPartyEnabled } from '../watch-party/enabled'

/** The most pages between Home and More: five tabs in all. */
export const MAX_PAGES = 3

/** `available`: the pages that are turned on. `inBar`: those with a tab, never none, so the bar has at least three tabs. */
export function useBarPages(): { available: BarPage[]; inBar: BarPage[]; setInBar: (pages: BarPage[]) => void } {
  const [chosen, setInBar] = useStored(BAR_PAGES)
  const [calendar] = useCalendarEnabled()
  const watchParty = useWatchPartyEnabled()
  const available = BAR_CHOICES.filter((page) => (page === 'calendar' ? calendar : page === 'watchParty' ? watchParty : true))
  const inBar = available.filter((page) => chosen.includes(page)).slice(0, MAX_PAGES)
  return { available, inBar: inBar.length ? inBar : ['library'], setInBar }
}

/** Back for a page's own screen: to More while the page has no tab, and none while it has one. */
export function useBackToMore(page: BarPage): (() => void) | undefined {
  const navigate = useNavigate()
  const { inBar } = useBarPages()
  return inBar.includes(page) ? undefined : () => revealFrom(navigate, '/more', 'close')
}
