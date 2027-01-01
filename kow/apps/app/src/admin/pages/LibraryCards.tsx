import { useId, useState } from 'react'
import {
  ChevronIcon, Collapse, DotsIcon, Menu, MovieIcon, SeriesIcon, SkeletonBar, usePhone, usePhoneLayout, type MenuEntry,
} from '@kow/shared'
import type { Job, LibraryCounts } from '../api/queries/jobs'
import { ProgressBar } from '../components/ProgressBar'
import { LibraryDetails, LibrarySheet } from './LibraryDetails'
import { Dash, ProgressNote, StatusPill } from './LibraryStatus'
import { libraryProgress, progressPercent, type LibraryRow } from './librariesModel'
import { AppLink, libraryPath } from '../router'
import { useLongPress } from '../hooks/useLongPress'
import './LibraryCards.css'

export interface LibraryCardActions {
  /** Open the library's page. */
  onOpen: (id: string) => void
  onEdit: (id: string) => void
  onRemove: (id: string) => void
  onScan: (id: string) => void
  onRefreshMetadata: (id: string) => void
  onCancel: (jobId: string) => void
  /** Open the rename preview of the library's files. */
  onRename: (id: string) => void
}

type Modifiers = { shift: boolean; meta: boolean; ctrl: boolean }

interface CardProps {
  row: LibraryRow
  counts: LibraryCounts | undefined
  jobs: Job[]
  now: Date
  open: boolean
  selecting: boolean
  selectedIds: ReadonlySet<string>
  onToggle: () => void
  onSelect: (id: string, modifiers: Modifiers) => void
  onLongPress: (id: string) => void
  actions: LibraryCardActions
  // What a row's menu offers when its row is one of several selected: the actions that apply to all.
  onScanSelected: () => void
  onRefreshSelected: () => void
  onRemoveSelected: () => void
}

function LibraryCard({ row, counts, jobs, now, open, selecting, selectedIds, onToggle, onSelect, onLongPress, actions, onScanSelected, onRefreshSelected, onRemoveSelected }: CardProps) {
  const { lib, running } = row
  const panelId = useId()
  const nameId = useId()
  const factsId = useId()
  // A phone: a compact row; a tap opens the details in a bottom sheet instead of unfolding them.
  const phone = usePhoneLayout()
  // A wide screen outside select mode splits the header into three zones: the chevron strip unfolds, the middle opens
  // the library, the menu strip opens the menu. Otherwise (860px and below, or select mode) the whole row is one target.
  const narrow = usePhone()
  const zones = !narrow && !selecting
  const [visited, setVisited] = useState(open)
  if (open && !visited) setVisited(true)

  const press = useLongPress(() => onLongPress(lib.id))

  const selected = selectedIds.has(lib.id)
  const many = selectedIds.size > 1 && selectedIds.has(lib.id)
  const items: MenuEntry[] = many ? [
    { group: `${selectedIds.size} libraries selected` },
    { label: 'Scan Selected', onSelect: onScanSelected },
    { label: 'Refresh Metadata of Selected', onSelect: onRefreshSelected },
    'separator',
    { label: 'Remove Selected', onSelect: onRemoveSelected },
  ] : [
    { label: 'Open Library', onSelect: () => actions.onOpen(lib.id) },
    { label: 'Scan Library', onSelect: () => actions.onScan(lib.id) },
    { label: 'Refresh Metadata', onSelect: () => actions.onRefreshMetadata(lib.id) },
    { label: 'Rename Files', onSelect: () => actions.onRename(lib.id) },
    ...(running ? [{ label: 'Cancel Job', onSelect: () => actions.onCancel(running.id) }] : []),
    'separator',
    { label: 'Edit Library', onSelect: () => actions.onEdit(lib.id) },
    { label: 'Remove Library', onSelect: () => actions.onRemove(lib.id) },
  ]

  const movies = lib.kind === 'movies'
  const count = movies ? counts?.movies : counts?.series
  const unit = movies ? (count === 1 ? 'movie' : 'movies') : (count === 1 ? 'show' : 'shows')
  const progress = libraryProgress(lib.id, lib.name, jobs)
  const percent = progress?.counts ? progressPercent(progress.counts) : undefined

  return (
    <li className="library-card" data-material="panel" data-selected={selected || undefined} data-open={open && !phone ? '' : undefined} data-zones={zones || undefined}>
      {/* With zones: the toggle is the chevron strip, the name link stretches over the middle, the menu trigger is the
          right strip. Without zones: the toggle covers the whole header (its ::after), and the name link (between 761
          and 860px) and the menu sit above it. One highlight moves between the zones (CSS only, LibraryCards.css). */}
      <div className="library-card-header">
        <span className="library-card-hl" aria-hidden="true" />
        <button
          type="button"
          className="library-card-toggle"
          aria-labelledby={nameId}
          aria-describedby={factsId}
          aria-expanded={phone ? undefined : open}
          aria-controls={phone ? undefined : panelId}
          aria-haspopup={phone ? 'dialog' : undefined}
          aria-pressed={selecting || selected ? selected : undefined}
          {...press.handlers}
          onClick={(event) => {
            if (press.swallowed(event)) return
            if (event.detail > 1) return
            if (selecting) onSelect(lib.id, { shift: event.shiftKey, meta: event.metaKey, ctrl: event.ctrlKey })
            else onToggle()
          }}
          onKeyDown={(event) => {
            if (selecting && event.key === 'Enter') {
              event.preventDefault()
              onToggle()
            }
          }}
          // A double-click edits only where a click does not open the library (Edit library is in the menu).
          onDoubleClick={zones || (selecting && narrow) ? undefined : () => actions.onEdit(lib.id)}
        >
          <ChevronIcon className="library-card-chevron" />
        </button>
        <span className="library-card-glyph" data-material="well">
          {movies ? <MovieIcon /> : <SeriesIcon />}
        </span>
        <span className="library-card-identity">
          <span className="library-card-name">
            {phone || selecting
              ? <span className="nm" id={nameId}>{lib.name}</span>
              : <AppLink className="nm" id={nameId} aria-describedby={factsId} to={libraryPath(lib.id)}>{lib.name}</AppLink>}
          </span>
          {progress && <ProgressNote progress={progress} percent={phone} />}
        </span>
        <span id={factsId} className="library-card-facts">
          <span className="library-card-count">{count === undefined ? <Dash title="Counts are unavailable right now." /> : `${count.toLocaleString('en-GB')} ${unit}`}</span>
          <span className="library-card-state"><StatusPill kind={row.kind} job={running} percent={phone ? undefined : percent} /></span>
        </span>
        <Menu
          label={many ? `Actions for ${selectedIds.size} selected libraries` : `Actions for ${lib.name}`}
          triggerClassName="icon-btn row-menu"
          triggerLabel={`Actions for ${lib.name}`}
          items={items}
        >
          <DotsIcon />
        </Menu>
      </div>
      {/* The line under the header: the card's bottom rim when folded, the divider above the details when unfolded. */}
      {progress && (
        <div className="library-card-line">
          {progress.counts
            ? <ProgressBar key={progress.key} variant="line" done={progress.counts.done} total={progress.counts.total} label={progress.label} />
            : <ProgressBar key={progress.key} variant="line" indeterminate done={0} total={0} label={progress.label} />}
        </div>
      )}
      {phone ? open && (
        <LibrarySheet onClose={onToggle} row={row} counts={counts} jobs={jobs} now={now}
          onOpen={actions.onOpen} onScan={actions.onScan} onRefreshMetadata={actions.onRefreshMetadata} onEdit={actions.onEdit}
        />
      ) : (
        <div id={panelId} aria-hidden={!open || undefined}>
          <Collapse open={open}>
            {visited && <LibraryDetails row={row} counts={counts} jobs={jobs} now={now}
              onOpen={actions.onOpen} onScan={actions.onScan} onRefreshMetadata={actions.onRefreshMetadata} onEdit={actions.onEdit}
            />}
          </Collapse>
        </div>
      )}
    </li>
  )
}

export function LibraryCards({ rows, counts, loading = false, ...props }: Omit<CardProps, 'row' | 'counts' | 'open' | 'onToggle'> & {
  rows: LibraryRow[]
  counts: Map<string, LibraryCounts>
  loading?: boolean
}) {
  const [expandedId, setExpandedId] = useState<string | null>(null)
  return (
    <ul className="library-cards" aria-label="Libraries" aria-busy={loading || undefined}>
      {loading && [0, 1, 2].map((index) => (
        <li key={index} className="library-card library-card-skeleton" data-material="panel" aria-hidden="true">
          <SkeletonBar width="60%" />
        </li>
      ))}
      {rows.map((row) => (
        <LibraryCard
          key={row.lib.id}
          row={row}
          counts={counts.get(row.lib.id)}
          open={expandedId === row.lib.id}
          onToggle={() => setExpandedId((current) => current === row.lib.id ? null : row.lib.id)}
          {...props}
        />
      ))}
    </ul>
  )
}
