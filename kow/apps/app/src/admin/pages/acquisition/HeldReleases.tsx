/* The releases that wait before kownip downloads them (the delay and the minimum age of the Downloads settings), under
   the queue. */
import { DownloadIcon, TrashIcon } from '@kow/shared'
import type { HeldRelease } from '../../api/queries/downloads'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { useTablePrefs } from '../../components/tablePrefs'
import { ACT_COLUMN, EPISODE_COLUMN, EpisodeCell, FORMATS_COLUMN, FormatsCell, Part, QUALITY_COLUMN, QualityCell, STATUS_COLUMN, StatusCell, Summary, TITLE_COLUMN, TitleCell, formatScore, formatsTitle, iconActionsWidth } from './DownloadCells'
import { heldStatus } from './heldModel'
import { episodeLabel, episodeSort, targetTitle } from './queueModel'
import { HELD_TABLE } from './tables'
import { useDownloadNow, useHeldRemove } from './useHeld'

/** The rows of one page. Few releases wait at a time, so the page switch shows only when there is a second page. */
const PAGE_SIZE = 50

type HeldColumn = 'title' | 'episode' | 'quality' | 'formats' | 'status' | 'act'

function HeldActions({ held, onRemove }: { held: HeldRelease; onRemove: (h: HeldRelease) => void }) {
  const now = useDownloadNow()
  return (
    <span className="dl-acts">
      <button
        type="button"
        className="icon-btn dl-ib"
        aria-label={`Download ${held.release_title} now`}
        title="Download now"
        disabled={now.pending}
        onClick={() => now.download(held)}
      >
        <DownloadIcon />
      </button>
      <button type="button" className="icon-btn dl-ib" aria-label={`Remove ${held.release_title}`} title="Remove" onClick={() => onRemove(held)}>
        <TrashIcon />
      </button>
    </span>
  )
}

export function HeldReleases({ items }: { items: HeldRelease[] }) {
  const prefs = useTablePrefs(HELD_TABLE, [])
  const removal = useHeldRemove()
  const columns: DataTableColumn<HeldRelease, HeldColumn>[] = [
    { ...TITLE_COLUMN, render: (h) => <TitleCell g={h} />, cellTitle: (h) => h.release_title, sortValue: (h) => targetTitle(h).toLowerCase() },
    { ...EPISODE_COLUMN, render: (h) => <EpisodeCell target={h.target} />, cellTitle: (h) => episodeLabel(h.target)?.sub, sortValue: (h) => episodeSort(h.target) },
    { ...QUALITY_COLUMN, render: (h) => <QualityCell g={h} />, cellTitle: (h) => h.quality_name ?? h.quality, sortValue: (h) => h.quality_name ?? h.quality },
    { ...FORMATS_COLUMN, render: (h) => <FormatsCell g={h} />, cellTitle: (h) => formatsTitle(h), sortValue: (h) => formatScore(h) },
    {
      ...STATUS_COLUMN,
      render: (h) => {
        const s = heldStatus(h)
        return <StatusCell word={s.word} tone={s.tone} percent={null} detail={{ text: s.detail, error: false }} />
      },
      cellTitle: (h) => [heldStatus(h).detail, h.releases > 1 ? `the best of ${h.releases} releases` : ''].filter(Boolean).join(' · '),
      sortValue: (h) => h.due_at,
    },
    { ...ACT_COLUMN, defaultWidth: iconActionsWidth(2), render: (h) => <HeldActions held={h} onRemove={removal.ask} /> },
  ]
  if (items.length === 0) return null
  return (
    <>
      <Summary><Part n={items.length}>{items.length === 1 ? ' release waits before the download' : ' releases wait before the download'}</Part></Summary>
      <DataTable className="dl-table dt-flat" rows={items} columns={columns} rowKey={(h) => h.id} label="Waiting Releases" prefs={prefs} fit pageSize={items.length > PAGE_SIZE ? PAGE_SIZE : undefined} />
      {removal.dialog}
    </>
  )
}
