import { useContext, useId, type ReactNode } from 'react'
import type { UseQueryResult } from '@tanstack/react-query'
import { ErrorPanel, SkeletonBar, Surface } from '@kow/shared'
import { AppLink, Link } from '../../router'
import { ChartKey, type ChartSeries } from '../../components/charts'
import { CellSize } from './cell'
import type { Attention } from './model'

/** A widget: its title with the range in it ("Playback activity · last 24 h") at the left of the head, and at the right its
    figures (`stats`), a link to its page and the range picker. It is a region named by the title. On the Dashboard it
    fills its cell. Elsewhere (a downloader's page) it is as high as its content, and `size` is its width there. */
export function Widget({ title, range, keys, stats, to, linkLabel = 'Insights', picker, size, children }: {
  title: string
  /** The range in words, after the title: "last 24 h". */
  range?: string
  /** The series of a compact chart in the widget: the head says what their colours mean. */
  keys?: readonly ChartSeries[]
  stats?: ReactNode
  /** An Insights page the head links to. */
  to?: string
  linkLabel?: string
  picker?: ReactNode
  size?: 'half' | 'wide' | 'narrow' | 'full'
  children: ReactNode
}) {
  const id = useId()
  const cell = useContext(CellSize)
  return (
    <Surface as="section" variant="data" className="dash-w" data-size={cell ?? size} data-cell={cell && ''} aria-labelledby={id}>
      <header className="dash-w-head">
        <h2 id={id}>{title}{range && <>{' '}<span className="dash-w-range">· {range}</span></>}</h2>
        {keys && keys.length > 0 && <ChartKeys series={keys} />}
        <div className="dash-w-tools">
          {stats && <span className="dash-w-stats">{stats}</span>}
          {to && <Link className="dash-w-link" to={to}>{linkLabel} <span aria-hidden="true">›</span></Link>}
          {picker && <div className="dash-w-picker">{picker}</div>}
        </div>
      </header>
      {cell ? <div className="dash-w-fill">{children}</div> : children}
    </Surface>
  )
}

/** What the colours of a compact chart mean: beside the title in a low cell with room for it, else in a line over the
    chart. The chart has the same list for screen readers. */
function ChartKeys({ series }: { series: readonly ChartSeries[] }) {
  return (
    <p className="dash-keys" data-many={series.length > 3 || undefined} aria-hidden="true">
      {series.map((s) => <span key={s.id}><ChartKey color={s.color} />{s.name}</span>)}
    </p>
  )
}

/** A Small widget: one figure with a line under it. The title links to the page with the rest, if there is one. `range` is in the name for
    a screen reader; the note says it to the eye. `text` sets a value that is words, not a number, one size down. */
export function Figure({ title, range, to, icon, value, note, tone, text, chart }: {
  title: string
  range?: string
  to?: string
  icon: ReactNode
  value: ReactNode
  note?: ReactNode
  tone?: 'positive' | 'negative'
  text?: boolean
  /** The figure over time, when the widget has read that anyway. */
  chart?: ReactNode
}) {
  const id = useId()
  const name = <>{title}{range && <span className="dash-sr"> · {range}</span>}</>
  return (
    <Surface as="section" variant="data" className="dash-w dash-figure" data-size="small" data-cell="" data-tone={tone} aria-labelledby={id}>
      <header className="dash-figure-head">
        <h2 id={id}>{to ? <Link className="dash-link" to={to}>{name}</Link> : name}</h2>
        <span className="dash-figure-icon" aria-hidden="true">{icon}</span>
      </header>
      {chart && <div className="dash-figure-chart">{chart}</div>}
      <p className="dash-figure-value" data-text={text || undefined}>{value}</p>
      {note && <div className="dash-figure-note">{note}</div>}
    </Surface>
  )
}

/** A Small widget that loads by itself: a flat bar before the first answer, then the figure, or what failed with Retry. */
export function QueryFigure<T>({ query, what, children, ...head }: {
  query: UseQueryResult<T>
  /** What it loads: "the egress". */
  what: string
  title: string
  range?: string
  to: string
  icon: ReactNode
  children: (data: T) => Pick<Parameters<typeof Figure>[0], 'value' | 'note' | 'tone' | 'text' | 'chart'>
}) {
  if (query.isPending) return <Figure {...head} value={<span role="status" aria-label={`Loading ${what}`}><SkeletonBar className="dash-figure-sk" /></span>} />
  if (query.isError) {
    return (
      <Figure
        {...head}
        value="—"
        note={<span role="alert">Could not load {what}. <button type="button" className="dash-retry" onClick={() => void query.refetch()}>Retry</button></span>}
      />
    )
  }
  return <Figure {...head} {...children(query.data)} />
}

/** The body of a widget that loads by itself: flat bars before the first answer, the error with Retry, then the body. A
    new range keeps the old figures on screen, dimmed, until its answer arrives. */
export function QueryBody<T>({ query, what, children }: { query: UseQueryResult<T>; what: string; children: (data: T) => ReactNode }) {
  if (query.isPending) {
    return (
      <div className="dash-w-body" role="status" aria-label={`Loading ${what}`} aria-busy="true">
        <SkeletonBar className="ins-sk-chart" />
      </div>
    )
  }
  if (query.isError) return <ErrorPanel error={query.error} title={`Could not load ${what}`} onRetry={() => void query.refetch()} />
  return (
    <div className="dash-w-body" data-stale={query.isPlaceholderData || undefined} aria-busy={query.isPlaceholderData || undefined}>
      {children(query.data)}
    </div>
  )
}

/** The band over the grid when something needs a person: one row per problem, its text linking to where it is fixed. */
export function AttentionBand({ items }: { items: Attention[] }) {
  const id = useId()
  if (items.length === 0) return null
  return (
    <Surface as="section" variant="panel" className="dash-attention" aria-labelledby={id}>
      <h2 id={id}>Needs Attention</h2>
      <ul className="dash-attention-list">
        {items.map((a) => {
          const text = a.to
            ? (a.app ? <AppLink className="dash-link" to={a.to}>{a.text}</AppLink> : <Link className="dash-link" to={a.to}>{a.text}</Link>)
            : a.text
          return (
            <li key={a.key}>
              <span>{text}</span>
              <span className={`pill ${a.tone}`}>{a.tone === 'negative' ? 'Failed' : 'Check'}</span>
            </li>
          )
        })}
      </ul>
    </Surface>
  )
}
