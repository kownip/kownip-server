import { useId, type ReactNode } from 'react'
import type { UseQueryResult } from '@tanstack/react-query'
import { ErrorPanel, InfoIcon, PinIcon, SkeletonBar, Surface, useStateChange } from '@kow/shared'
import { Link as RouterLink } from 'react-router'
import { AppLink } from '../../router'
import { useDetailLinks } from './detailContext'
import type { InsightsRange, InsightsSessionFilters, InsightsTitleRef } from '../../api/queries/insights'
import { startsBeforeHistory, titleText } from './insightsModel'
import { PIN_CARDS, usePins, type PinId } from './pins'
import { dateText } from '../../dates'

/** What every tab gets from the page: the parameters of its call, and whether the range is "All time". */
export interface TabProps { filters: InsightsSessionFilters; all: boolean }

/** A tab's row of figures, over its cards. It is a region named "Overview"; `about` says what the figures count, in a
    line under them. Three figures share the row; four go two across on a narrow page and four across on a wide one. */
export function Kpis({ about, children }: { about?: string; children: ReactNode[] }) {
  return (
    <section className="ins-kpis-block" aria-label="Overview">
      <div className="ins-kpis" data-count={children.length}>{children}</div>
      {about && <p className="ins-about">{about}</p>}
    </section>
  )
}

/** The control that pins a card to the Dashboard, or takes it off. It is a toggle button: the name stays the same and
    `aria-pressed` says whether the card is on the Dashboard. */
function PinButton({ id }: { id: PinId }) {
  const { has, toggle } = usePins()
  const pinned = has(id)
  const title = PIN_CARDS[id].title
  const button = useStateChange<HTMLButtonElement>(pinned)
  return (
    <button
      ref={button}
      type="button"
      className="icon-btn ins-pin"
      aria-pressed={pinned}
      aria-label={`Pin ${title} to the dashboard`}
      title={pinned ? `${title} is on the dashboard. Select to remove it.` : `Pin ${title} to the dashboard`}
      onClick={() => toggle(id)}
    >
      <PinIcon />
    </button>
  )
}

/** A card of a tab: its title and what it shows at the top left, its toggles (`actions`) and, for a card that can go on
    the Dashboard (`pin`), the pin button at the top right, and the chart or list under them. It is a region named by
    its title. */
export function Card({ title, about, actions, pin, children }: { title: string; about?: ReactNode; actions?: ReactNode; pin?: PinId; children: ReactNode }) {
  const id = useId()
  return (
    <Surface as="section" variant="data" className="ins-card" aria-labelledby={id}>
      <div className="ins-card-head" data-pin-only={(pin && !actions) || undefined}>
        <div className="ins-card-text">
          <h2 id={id}>{title}</h2>
          {about && <p>{about}</p>}
        </div>
        {(actions || pin) && (
          <div className="ins-card-actions">
            {actions}
            {pin && <PinButton id={pin} />}
          </div>
        )}
      </div>
      {children}
    </Surface>
  )
}

/** One of two lists in a card, under its own small heading, so the lists do not read as one. */
export function CardPart({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="ins-part">
      <h3>{title}</h3>
      {children}
    </div>
  )
}

/** Two cards side by side on a wide page, one over the other on a narrow one. */
export function Pair({ children }: { children: ReactNode }) {
  return <div className="ins-pair">{children}</div>
}

/** The line a card shows in place of an empty list. */
export function CardEmpty({ children }: { children: ReactNode }) {
  return <p className="chart-empty chart-empty-list">{children}</p>
}

/** One row of a card's list: an optional picture, the name with a pill after it, the lines under it, and a figure or
    pill at the right. Rows go in a `Rows` list. */
export function Item({ icon, name, badge, desc, details, meta, end, className }: {
  icon?: ReactNode
  name: ReactNode
  badge?: ReactNode
  desc?: ReactNode
  details?: ReactNode
  meta?: ReactNode
  end?: ReactNode
  className?: string
}) {
  return (
    <li className={className ? `ins-item ${className}` : 'ins-item'}>
      {icon && <span className="ins-item-icon">{icon}</span>}
      <span className="ins-item-text">
        <span className="ins-item-name">{name}{badge}</span>
        {desc && <span className="ins-item-desc">{desc}</span>}
        {details && <span className="ins-item-desc">{details}</span>}
        {meta && <span className="ins-item-meta">{meta}</span>}
      </span>
      {end && <span className="ins-item-end">{end}</span>}
    </li>
  )
}

/** A small table in a card: a caption for screen readers, the column heads and the rows. The first column names the
    row; the others are figures, set at the right. On a narrow page it scrolls sideways inside its card. */
export function MiniTable({ label, heads, rows }: { label: string; heads: string[]; rows: { key: string; cells: ReactNode[] }[] }) {
  return (
    <div className="ins-table-scroll">
      <table className="ins-mini">
        <caption className="ins-sr">{label}</caption>
        <thead>
          <tr>{heads.map((h, i) => <th key={h} scope="col" data-num={i > 0 || undefined}>{h}</th>)}</tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.key}>
              {r.cells.map((cell, i) => (i === 0 ? <th key={i} scope="row">{cell}</th> : <td key={i} data-num>{cell}</td>))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

/** A movie or show. On a page with detail sheets (Insights, History) it opens the title's sheet; elsewhere (the
    Dashboard) it links to the title's page in the app. */
export function TitleLink({ title }: { title: InsightsTitleRef }) {
  const links = useDetailLinks()
  if (links) return <RouterLink className="ins-link" to={links.title(title)}>{titleText(title)}</RouterLink>
  return <AppLink className="ins-link" to={`/title/${encodeURIComponent(title.id)}`}>{titleText(title)}</AppLink>
}

/** What the history does not cover. With no history at all, kownip starts recording now; with a range that starts
    before the history, the first days are empty because nothing was recorded then, not because nobody watched. For
    "All time" the charts start where the history does, so that is what the note says. */
export function HistoryNotes({ range, all }: { range: InsightsRange; all: boolean }) {
  if (range.history_since === null) {
    return (
      <p className="ins-note" role="note">
        <InfoIcon />
        <span>Nothing recorded yet. kownip records each playback session from now on.</span>
      </p>
    )
  }
  if (!startsBeforeHistory(range)) return null
  const since = dateText(range.history_since, range.tz)
  return (
    <p className="ins-note" role="note">
      <InfoIcon />
      <span>
        {all
          ? `Recorded since ${since}, so "All time" starts there.`
          : `Recorded since ${since}. The days before it show no playback.`}
      </span>
    </p>
  )
}

/** A card while its figures are on the way: a title line, a description line and the chart's box, in flat bars. */
function CardSkeleton() {
  return (
    <Surface as="div" variant="data" className="ins-card" aria-hidden="true">
      <div className="ins-card-text">
        <SkeletonBar className="ins-sk-title" />
        <SkeletonBar className="ins-sk-line" />
      </div>
      <SkeletonBar className="ins-sk-chart" />
    </Surface>
  )
}

/** The shape of a tab while its first answer is on the way: the row of figures, a full-width card and two cards side by
    side, no bare "Loading…". */
export function TabSkeleton({ label }: { label: string }) {
  return (
    <div className="ins-tab" role="status" aria-label={label} aria-busy="true">
      <div className="ins-kpis" data-count={4} aria-hidden="true">
        {Array.from({ length: 4 }, (_, t) => <SkeletonBar key={t} className="ins-sk-tile" />)}
      </div>
      <CardSkeleton />
      <div className="ins-pair">
        <CardSkeleton />
        <CardSkeleton />
      </div>
    </div>
  )
}

/** A tab's states around its body: the skeleton before the first answer, the error with Retry, then the notes about the
    history and the body. While a new range loads, the old figures stay on screen, dimmed. */
export function TabBody<T extends { range: InsightsRange }>({ query, what, all, children }: {
  query: UseQueryResult<T>
  /** What the tab loads, for the loading and error lines: "the playback figures". */
  what: string
  all: boolean
  children: (data: T) => ReactNode
}) {
  if (query.isPending) return <TabSkeleton label={`Loading ${what}`} />
  if (query.isError) return <ErrorPanel error={query.error} title={`Could not load ${what}`} onRetry={() => void query.refetch()} />
  const data = query.data
  return (
    <div className="ins-tab" data-stale={query.isPlaceholderData || undefined} aria-busy={query.isPlaceholderData || undefined}>
      <HistoryNotes range={data.range} all={all} />
      {children(data)}
    </div>
  )
}
