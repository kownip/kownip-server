import { useRef, type ReactNode } from 'react'
import { DriveIcon, PauseIcon, PlayIcon, TrashIcon, useErrorToast, useToast } from '@kow/shared'
import { AppLink, Link } from '../../router'
import { downloaderPath } from '../../components/navItems'
import { useFitCount } from '../../hooks/useFitCount'
import { retryImportLabel } from '../../../queries/downloads'
import { usePauseGrab, useResumeGrab, useRetryGrabImport, type Grab, type QueueEntry } from '../../api/queries/downloads'
import { DETAIL_SEP, type StatusTone, episodeHref, episodeLabel, progressPercent, statusDetail, statusTone, statusWord, targetTitle, titleHref } from './queueModel'

/** The Title cell: the title (with the film's year), linked to its title page, then the release name, faint, on one
    line. */
export function TitleCell({ g }: { g: Pick<Grab, 'target' | 'release_title'> }) {
  const href = titleHref(g.target)
  return (
    <>
      {href ? <AppLink className="dl-t1 dl-link" to={href}>{targetTitle(g)}</AppLink> : <span className="dl-t1">{targetTitle(g)}</span>}
      {g.target && <span className="dl-t2">{g.release_title}</span>}
    </>
  )
}

/** The release as the indexer named it. With the indexer's page for it (`info_url`), the name is a link to that page, in
    a new tab. Only the text is the link, not the cell. A click on it does not select the row. */
export function ReleaseCell({ title, url, indexer }: { title: string; url: string | null; indexer: string | null }) {
  if (!url) return <span className="dl-t1">{title}</span>
  return (
    <a className="dl-t1 dl-link" href={url} target="_blank" rel="noopener noreferrer"
      aria-label={`Open ${title} on ${indexer ?? "the indexer's page"}`} onClick={(e) => e.stopPropagation()}>
      {title}
    </a>
  )
}

/** The Episode cell: `3x12 (60)` over the episode's title, `2x01–10` over the count, or `Film`. */
export function EpisodeCell({ target }: { target: Grab['target'] }) {
  const label = episodeLabel(target)
  if (!label) return null
  const href = episodeHref(target)
  const main = (
    <>
      {label.main}
      {label.absolute != null && <span className="dl-abs"> ({label.absolute})</span>}
    </>
  )
  return (
    <>
      {href ? (
        // The series page opens with the hero folded, so the focused episode is in view.
        <AppLink className="dl-t1 dl-ep dl-link" to={href} state={{ collapseHero: true }}>{main}</AppLink>
      ) : (
        <span className="dl-t1 dl-ep">{main}</span>
      )}
      {label.sub && <span className="dl-t2 dl-ep-sub">{label.sub}</span>}
    </>
  )
}

/** moss sends the display name with the key; it leaves the name out only for a key it does not know, and then the key shows. */
export function QualityCell({ g }: { g: Pick<Grab, 'quality' | 'quality_name'> }) {
  return g.quality ? <span className="pill neutral"><span className="pill-label">{g.quality_name ?? g.quality}</span></span> : null
}

/** `+1200`, `-50`, `0`. */
const signed = (n: number) => (n > 0 ? `+${n}` : String(n))

/** The Formats cell: each custom format the release matched with its score, then its languages. They stay on one line,
    so every row of the table is the same height: the chips that do not fit are replaced by a `+N` chip. The cell's
    hover text (`formatsTitle`) names them all. */
export function FormatsCell({ g }: { g: Pick<Grab, 'custom_formats' | 'languages'> }) {
  const row = useRef<HTMLSpanElement>(null)
  const chips = [
    ...g.custom_formats.map((f) => ({ key: `cf:${f.name}`, text: `${f.name} ${signed(f.score)}`, node: <span className="dl-cf">{f.name} <span className="dl-cf-score">{signed(f.score)}</span></span> })),
    ...g.languages.map((l) => ({ key: `lang:${l}`, text: l, node: <span className="dl-lang">{l}</span> })),
  ]
  const shown = useFitCount(row, chips.length, chips.map((c) => c.text).join('|'))
  if (chips.length === 0) return null
  const hidden = chips.slice(shown)
  return (
    <span ref={row} className="dl-chips">
      {chips.map((c, i) => (
        <span key={c.key} className="dl-chip" data-fit-item="" data-fit-hidden={i >= shown || undefined}>{c.node}</span>
      ))}
      {/* Always in the row, so its width is known before it is needed; out of the flow while every chip fits. */}
      <span className="dl-lang dl-more" data-fit-more="" data-fit-hidden={hidden.length === 0 || undefined} aria-label={hidden.length > 0 ? `Also ${hidden.map((c) => c.text).join(', ')}` : undefined}>
        +{hidden.length || chips.length}
      </span>
    </span>
  )
}

/** The hover text of the Formats cell. */
export const formatsTitle = (g: Pick<Grab, 'custom_formats' | 'languages'>) =>
  [...g.custom_formats.map((f) => `${f.name} ${signed(f.score)}`), ...g.languages].join(', ') || undefined

/** The total custom format score, for sorting. */
export const formatScore = (g: Pick<Grab, 'custom_formats'>) => g.custom_formats.reduce((sum, f) => sum + f.score, 0)

/** The Status cell: the word in its tone and the percent at the end of the line; a thin bar under them while the
    percent is known; then the detail. The detail wraps between its parts (the sizes, the time left), so no part is cut
    short at the column's width. An error keeps one line, cut short. */
export function StatusCell({ word, tone, percent, detail }: { word: string; tone: StatusTone; percent: number | null; detail: { text: string; error: boolean } }) {
  const bar = percent != null && !detail.error
  return (
    <>
      <span className="dl-st">
        <span className={`dl-word tone-${tone}`}>{word}</span>
        {bar && <span className="dl-pct">{percent}%</span>}
      </span>
      {bar && (
        <span className={`dl-bar tone-${tone}`} aria-hidden="true">
          <span style={{ width: `${Math.min(100, Math.max(0, percent))}%` }} />
        </span>
      )}
      {detail.text && (detail.error ? (
        <span className="dl-t3 dl-detail dl-error">{detail.text}</span>
      ) : (
        <span className="dl-t3 dl-detail">
          {detail.text.split(DETAIL_SEP).map((part, i) => <span key={i} className="dl-detail-part">{part}</span>)}
        </span>
      ))}
    </>
  )
}

export const QueueStatusCell = ({ entry }: { entry: QueueEntry }) => (
  <StatusCell word={statusWord(entry)} tone={statusTone(entry)} percent={progressPercent(entry)} detail={statusDetail(entry)} />
)

/** Which of its optional buttons a queue row shows. QueueActions draws from it and actionsWidth sizes the column from
    it, so the two cannot disagree. Remove always shows. `builtin` holds the ids of the built-in clients: their rows link
    to the page of that downloader. */
const queueButtons = (entry: Pick<QueueEntry, 'state' | 'can_pause' | 'client_id'>, builtin: ReadonlySet<string>) => ({
  retry: entry.state === 'import_failed',
  pause: entry.can_pause,
  details: entry.client_id != null && builtin.has(entry.client_id),
})

/** The row's actions: Retry Import (Import Anyway for a file named after another film) on a failed import (always shown), then Pause or Resume where the client can pause,
    Details for a download of a built-in client (on its downloader's page), then Remove. The icon buttons show on hover at desktop
    width. */
export function QueueActions({ entry, onRemove, builtin }: { entry: QueueEntry; onRemove: (e: QueueEntry) => void; builtin: ReadonlySet<string> }) {
  const toast = useToast()
  const showError = useErrorToast()
  const retryImport = useRetryGrabImport()
  const pause = usePauseGrab()
  const resume = useResumeGrab()
  const paused = entry.live?.status === 'paused'
  const shows = queueButtons(entry, builtin)
  return (
    <span className="dl-acts">
      {shows.retry && (
        <button
          type="button"
          className="btn sm"
          aria-label={`${retryImportLabel(entry.other_title)} of ${entry.release_title}`}
          disabled={retryImport.isPending}
          onClick={() => retryImport.mutate({ id: entry.id, anyway: entry.other_title }, { onSuccess: () => toast('Trying the import again…'), onError: (err) => showError(err, "Couldn't retry the import") })}
        >
          {retryImportLabel(entry.other_title)}
        </button>
      )}
      {shows.pause && (paused ? (
        <button
          type="button"
          className="icon-btn dl-ib"
          aria-label={`Resume ${entry.release_title}`}
          title="Resume"
          disabled={resume.isPending}
          onClick={() => resume.mutate(entry.id, { onSuccess: () => toast(`Resumed ${entry.release_title}.`), onError: (err) => showError(err, "Couldn't resume the download") })}
        >
          <PlayIcon />
        </button>
      ) : (
        <button
          type="button"
          className="icon-btn dl-ib"
          aria-label={`Pause ${entry.release_title}`}
          title="Pause"
          disabled={pause.isPending}
          onClick={() => pause.mutate(entry.id, { onSuccess: () => toast(`Paused ${entry.release_title}.`), onError: (err) => showError(err, "Couldn't pause the download") })}
        >
          <PauseIcon />
        </button>
      ))}
      {shows.details && (
        <Link className="icon-btn dl-ib" to={`${downloaderPath(entry.client_id!)}?job=${encodeURIComponent(entry.client_item_id)}`} aria-label={`Details of ${entry.release_title} in ${entry.client_name ?? 'its downloader'}`} title="Details">
          <DriveIcon />
        </Link>
      )}
      <button type="button" className="icon-btn dl-ib" aria-label={`Remove ${entry.release_title}`} title="Remove" onClick={() => onRemove(entry)}>
        <TrashIcon />
      </button>
    </span>
  )
}

/* The Actions column's parts, as the CSS draws them: the cell's padding (--gap on each side), an icon button
   (--control-height), the space between buttons (.dl-acts) and the Retry Import button (.btn.sm, 106 px in Chrome with Inter, Import Anyway 121;
   the rest is room for a font that sets it wider). */
const ACT_PADDING = 2 * 14
const ICON_BUTTON = 36
const BUTTON_GAP = 2
const RETRY_BUTTON = 116
const ANYWAY_BUTTON = 126

/** The Actions column's width for these queue entries: the buttons of the row that has the most, so the column keeps
    room for Retry import only while a row shows it. With no entry (a finished grab has none) only the padding is
    left. */
export function actionsWidth(entries: readonly Pick<QueueEntry, 'state' | 'can_pause' | 'client_id' | 'other_title'>[], builtin: ReadonlySet<string>): number {
  let widest = 0
  for (const entry of entries) {
    const shows = queueButtons(entry, builtin)
    const buttons = [...(shows.retry ? [entry.other_title ? ANYWAY_BUTTON : RETRY_BUTTON] : []), ...(shows.pause ? [ICON_BUTTON] : []), ...(shows.details ? [ICON_BUTTON] : []), ICON_BUTTON]
    const width = buttons.reduce((sum, button) => sum + button, 0) + BUTTON_GAP * (buttons.length - 1)
    widest = Math.max(widest, width)
  }
  return ACT_PADDING + widest
}

/** One part of a summary line: the number in the text colour, then its words. */
export const Part = ({ n, children, tone }: { n: string | number; children: string; tone?: 'negative' }) => (
  <span className="dl-part"><b className={tone ? `tone-${tone}` : undefined}>{n}</b>{children}</span>
)

/** The line over a table. The caller leaves out the parts at zero. */
export const Summary = ({ children }: { children: ReactNode }) => <p className="dl-summary">{children}</p>

// The columns the queue, the history and one request's downloads share. Title takes the slack. The default widths
// leave each column room for its usual content: Episode `3x12 (60)` and the start of the episode title, Quality one
// pill, Formats its first chip, Status a live line. The tables pass `fit`, so where the content area is too narrow for
// them (the narrowest wide layout is 1321 px with the side menu open, 990 px) the columns give up width down to their
// minimums: Episode still holds `3x12 (60)`, Quality and Formats the start of a pill and a chip, Status its first line
// and each part of its detail; each cell's hover text has the rest.
export const TITLE_COLUMN = { id: 'title', header: 'Title', hideable: false, minWidth: 180, cellClassName: 'dl-title', label: false } as const

export const EPISODE_COLUMN = { id: 'episode', header: 'Episode', defaultWidth: 160, minWidth: 100, cellClassName: 'dl-episode', label: false } as const

export const QUALITY_COLUMN = { id: 'quality', header: 'Quality', defaultWidth: 168, minWidth: 132, cellClassName: 'dl-quality', label: false } as const

export const FORMATS_COLUMN = { id: 'formats', header: 'Formats', defaultWidth: 200, minWidth: 120, cellClassName: 'dl-formats', label: false } as const

/** The Status column, from widths measured in Chrome with Inter, plus the cell's padding (28 px). The minimum (226)
    holds the widest first line (`Adding to library  100%`, 166 px) and the widest part of a detail with its separator
    (`Waiting for the Usenet provider ·`, 198 px), so nothing is cut; a live detail such as `7.5 of 15.6 GB · 1 min
    left` (159 px) stays on one line. The default (236) also keeps `15.6 of 15.6 GB · 10 h 55 min left` (207 px) on one
    line. */
export const STATUS_COLUMN = { id: 'status', header: 'Status', defaultWidth: 236, minWidth: 226, cellClassName: 'dl-status', label: false } as const

/** The Actions column's width for `n` icon buttons on every row. */
export const iconActionsWidth = (n: number) => ACT_PADDING + n * ICON_BUTTON + (n - 1) * BUTTON_GAP

/** The Actions column. Each table sets its width:`actionsWidth` of the rows for queue entries. */
export const ACT_COLUMN = { id: 'act', header: 'Actions', headerHidden: true, hideable: false, resizable: false, label: false, cellClassName: 'act dl-act', pinned: 'right' } as const
