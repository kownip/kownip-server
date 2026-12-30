// The phone's bottom bar: Home and More always, and between them one to three pages that the person chooses and orders in Preferences.
// More lists every page in the same order, so a page without a tab is still one tap away.
import { useNavigate } from 'react-router'
import { revealFrom, useStored } from '@kow/shared'
import { useCalendarEnabled } from '../calendar/settings'
import { moveRow, orderRows } from '../home/rowOrder'
import { BAR_CHOICES, BAR_ORDER, BAR_PAGES, type BarPage } from '../storageKeys'
import { useWatchPartyEnabled } from '../watch-party/enabled'

/** The most pages between Home and More: five tabs in all. */
export const MAX_PAGES = 3

/** The pages of the bar, in the person's order. `available`: the pages that are turned on. `inBar`: those with a tab, never none, so
    the bar has at least three tabs. */
export function useBarPages() {
  const [chosen, setChosen] = useStored(BAR_PAGES)
  const [saved, setSaved] = useStored(BAR_ORDER)
  const [calendar] = useCalendarEnabled()
  const watchParty = useWatchPartyEnabled()
  const order = orderRows(saved, BAR_CHOICES) as BarPage[]
  const available = order.filter((page) => (page === 'calendar' ? calendar : page === 'watchParty' ? watchParty : true))
  const some = available.filter((page) => chosen.includes(page)).slice(0, MAX_PAGES)
  const inBar: BarPage[] = some.length ? some : ['library']
  const standard = BAR_PAGES.initial
  return {
    available, inBar, setInBar: setChosen,
    /** Moves a page to a place among the ones that are turned on. */
    move: (page: BarPage, to: number) => setSaved([...moveRow(saved, BAR_CHOICES, new Set(available), page, to)] as BarPage[]),
    /** Back to the first pages in the first order. None when nothing is changed. */
    reset: order.some((page, i) => page !== BAR_CHOICES[i]) || chosen.length !== standard.length || standard.some((page) => !chosen.includes(page))
      ? () => { setSaved([]); setChosen(standard) } : undefined,
  }
}

/** Back for a page's own screen: to More while the page has no tab, and none while it has one. */
export function useBackToMore(page: BarPage): (() => void) | undefined {
  const navigate = useNavigate()
  const { inBar } = useBarPages()
  return inBar.includes(page) ? undefined : () => revealFrom(navigate, '/more', 'close')
}
