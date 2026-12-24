// A section's pages where the side rail does not list them: a selector under the title for its pages, wherever the rail is a
// bottom bar (usePhone), and on a phone a gear on the title row for its settings view. Both come from SECTION_PAGES; a wide screen keeps the title row's toggles and the tab strips. Both replace
// the history entry, so Back (or a swipe back) leaves the section instead of stepping through its pages.
import { usePhone, usePhoneLayout } from '@kow/shared'
import { LineTabs } from './LineTabs'
import { SECTION_PAGES } from './navItems'
import { SettingsButton } from './SettingsToggle'
import { useLocation, useNavigate } from '../router'
import { useArrival } from '../../useArrival'
import './SectionNav.css'

const isIn = (pathname: string, to: string) => pathname === to || pathname.startsWith(`${to}/`)

/** The settings button at the right end of the title row (phone only), with the same icon as the wide screen's Settings
    button (SlidersIcon). On the settings view it is lit and goes back to the page. */
export function SectionGear({ page }: { page: string }) {
  const phone = usePhoneLayout()
  const navigate = useNavigate()
  const { pathname } = useLocation()
  const settings = SECTION_PAGES[page]?.find((p) => p.settings)
  if (!phone || !settings) return null
  const open = isIn(pathname, settings.to)
  return <SettingsButton title={settings.label} open={open} onClick={() => navigate(open ? page : settings.to, { replace: true })} />
}

/** The selector of a section's pages under its title, when the section has more than one. The current page
    is the longest match of the route. The tabs are the underlined ones of a page of data (as Insights): the folder and the
    chips are for settings, so a person can tell pages from settings. */
export function SectionNav({ page }: { page: string }) {
  const bar = usePhone()
  const navigate = useNavigate()
  const { pathname } = useLocation()
  const pages = (SECTION_PAGES[page] ?? []).filter((p) => !p.settings)
  const current = pages.filter((p) => isIn(pathname, p.to)).sort((a, b) => b.to.length - a.to.length)[0]
  // Each page draws this bar again. After a tab it stays on the screen, and only the rest of the page fades in (SectionNav.css).
  const arrived = useArrival(`pages of ${page}`, current?.to ?? null)
  if (!bar || pages.length < 2) return null
  return (
    <div className="section-nav" data-arrived={arrived || undefined}>
      <LineTabs label={`${pages[0]!.label} pages`} prefix="section" tabs={pages.map((p) => ({ id: p.to, label: p.label }))} value={current?.to ?? pages[0]!.to}
        onChange={(to) => navigate(to, { replace: true })} />
    </div>
  )
}

