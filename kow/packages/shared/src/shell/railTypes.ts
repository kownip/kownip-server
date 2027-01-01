import { type ReactNode } from 'react'

/** One destination in the side rail. `to` is a path in the app (with any mount point already in it). */
export interface ShellItem {
  to: string
  label: string
  /** A shorter name for the phone's tab bar, where there is little room. */
  short?: string
  icon: ReactNode
  /** Takes over the navigation (a page transition, say) instead of a plain link. */
  onSelect?: () => void
  /** A list of its own under the destination (Browse's pinned libraries and servers). Wide side rail only: the phone's
      tab bar and a collapsed side rail have no room for it. */
  sub?: ReactNode
  /** Folds `sub` away (it unfolds again when false). The page decides, usually from the route. */
  folded?: boolean
  /** Pressing the destination from one of its own pages goes to it, instead of folding `sub`. */
  leaveSub?: boolean
  /** A count on the icon (open issues, say). Nothing shows at 0. `badgeLabel` names it for screen readers. */
  badge?: number
  badgeLabel?: string
}

export interface ShellProps {
  /** The side rail's destinations, in the groups a divider separates. */
  groups: ShellItem[][]
  /** The link above the side rail that leaves this area for the rest of the app. */
  exit?: { href: string; label: string; onSelect?: (source?: 'keyboard') => void }
  /** Escape activates the exit when no menu or dialog is open. */
  exitOnEscape?: boolean
  /** With exitOnEscape, on a page below another (a job of Jobs, a downloader under Clients): Escape goes up to that
      page instead of leaving the area. */
  up?: () => void
  /** Pages are keyed by route so each fades in. Where several routes are one page (tabs in the path), this maps them to one key so the page stays and its tabs animate. */
  pageKey?: (pathname: string) => string
  /** The current page uses the canvas's full width. Every other page is at most `--page-w` wide and centred. */
  wide?: boolean | 'most'
  /** Where the mark and name in the header go. */
  brandHref: string
  brandLabel: string
  /** Extra class on the header bar. */
  barClassName?: string
  /** The header's middle. Without it, the middle from `ShellBar`. */
  middle?: ReactNode
  /** Header buttons just before the account menu. Without them, the actions from `ShellBar`. */
  actions?: ReactNode
  /** The account menu. */
  account: ReactNode
  /** On a phone only these destinations get a tab; the rest sit behind a More tab at `morePath`. Leave both out
      to give every destination a tab. */
  primary?: ReadonlySet<string>
  morePath?: string
  /** The client's phone chrome (a top bar and a bottom tab strip). In the phone layout it replaces the header and the
      side rail. `hidden` is true while the page scrolls down. Admin leaves it out and keeps its own frame. */
  phone?: (hidden: boolean) => ReactNode
  /** The phone top bar alone (the admin portal): in the phone layout it replaces the header, and the side rail stays.
      `hidden` is true while the page scrolls down. */
  phoneBar?: (hidden: boolean) => ReactNode
}

/** The destinations numbered by both rail shortcut modes, in visible order. */
export function visibleRailLinks(root: ParentNode): HTMLAnchorElement[] {
  return Array.from(root.querySelectorAll<HTMLAnchorElement>('.side-rail-list > li.exit > a, .side-rail-list > li > a[data-to]'))
    .filter((link) => link.getClientRects().length > 0)
}
