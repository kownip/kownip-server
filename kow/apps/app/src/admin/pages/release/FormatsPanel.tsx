import { useState } from 'react'
import { CloneIcon, DotsIcon, DownloadIcon, Menu, UploadIcon, useToast } from '@kow/shared'
import { useCustomFormats, type CustomFormat, type CustomFormatInput } from '../../api/queries/formats'
import { useQualityProfiles } from '../../api/queries/qualities'
import type { DataTableColumn } from '../../components/DataTable'
import { FormatModal } from '../../components/FormatModal'
import { RuleList } from '../../components/RuleList'
import { ExportDialog, ImportDialog, type RuleExport } from '../../components/RuleTransfer'
import { SettingsCard } from '../../components/SettingsCard'
import { originSegments } from '../../components/originSegments'
import { localStorageTablePrefs } from '../../components/tablePrefs'
import { Tip } from '../../components/Toolbar'
import { ADMIN_TABLES, RULE_PAGE_VIEW } from '../../storageKeys'
import { byName } from '../acquisitionModel'
import { conditionTitle, describe, fromFormat } from '../formatModel'
import { originTip, originWords } from '../rulePresetModel'
import { plural as countOf } from '../ruleFileModel'

const TABLE = localStorageTablePrefs(ADMIN_TABLES.formats)

/** What the editor is open for: a new format, one read from a file (`start`), a copy of one (`cloneId`), or one format by id. */
type Open = { id?: string; cloneId?: string; start?: CustomFormatInput } | null
type ColumnId = 'name' | 'conditions' | 'inName' | 'scores' | 'origin' | 'act'

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`
const signed = (score: number) => `${score > 0 ? '+' : ''}${score.toLocaleString('en-GB')}`

/** The custom formats, with their editor. */
export function FormatsPanel() {
  const toast = useToast()
  const formatsQ = useCustomFormats()
  const profilesQ = useQualityProfiles()
  const [open, setOpen] = useState<Open>(null)
  const [exporting, setExporting] = useState<RuleExport>()
  const [importing, setImporting] = useState(false)

  const formats = formatsQ.data?.items ?? []
  const editing = formats.find((f) => f.id === open?.id)
  const cloning = formats.find((f) => f.id === open?.cloneId)
  const exportOf = (...chosen: CustomFormat[]) =>
    setExporting({ kind: 'custom-formats', name: chosen.length === 1 ? chosen[0]!.name : countOf(chosen.length, 'custom-formats'), ids: chosen.map((f) => f.id) })
  const conditionsOf = (format: CustomFormat) => fromFormat(format).conditions
  /** The score of the format in each profile that scores it: "HD +10". */
  const scoresOf = (format: CustomFormat) => byName(profilesQ.data?.items ?? []).flatMap((profile) => {
    const score = (profile.scores ?? []).find((each) => each.format === format.id)?.score
    return score ? [`${profile.name} ${signed(score)}`] : []
  })

  const columns: DataTableColumn<CustomFormat, ColumnId>[] = [
    { id: 'name', header: 'Name', hideable: false, label: false, minWidth: 190, cellClassName: 'name', cellTitle: (f) => f.name, sortValue: (f) => f.name.toLowerCase(), render: (f) => <span className="nm">{f.name}</span> },
    { id: 'conditions', header: 'Conditions', defaultWidth: 340, minWidth: 160, cellClassName: 'dim', sortValue: (f) => f.conditions.length,
      render: (f) => <span className="rule-text">{f.conditions.length} · {conditionsOf(f).map(conditionTitle).join(', ')}</span>,
      cellTitle: (f) => conditionsOf(f).map(describe).join('\n') },
    { id: 'inName', header: 'In File Name', defaultWidth: 112, minWidth: 100, cellClassName: 'dim', headerTitle: 'Its name can go in a file name', sortValue: (f) => (f.include_in_name ? 0 : 1), render: (f) => (f.include_in_name ? 'Yes' : 'No') },
    { id: 'scores', header: 'Scores', defaultWidth: 300, minWidth: 140, cellClassName: 'dim', headerTitle: 'Its score in each profile that uses it', sortValue: (f) => scoresOf(f).length, render: (f) => <span className="rule-text">{scoresOf(f).join(', ') || '—'}</span>, cellTitle: (f) => scoresOf(f).join('\n') || undefined },
    { id: 'origin', header: 'From', defaultWidth: 180, minWidth: 110, cellClassName: 'dim', headerTitle: 'The guide it was added from', sortValue: (f) => originWords(f.origin).join() || undefined, render: (f) => <span className="rule-text">{originWords(f.origin).join(', ') || '—'}</span>, cellTitle: (f) => originTip(f.origin) },
    { id: 'act', header: 'Actions', headerHidden: true, hideable: false, resizable: false, label: false, defaultWidth: 44, cellClassName: 'act', pinned: 'right',
      render: (f) => (
        <Menu label={`Actions for ${f.name}`} triggerClassName="icon-btn row-menu" triggerLabel={`Actions for ${f.name}`}
          items={[
            { label: 'Edit', onSelect: () => setOpen({ id: f.id }) },
            { label: 'Clone', onSelect: () => setOpen({ cloneId: f.id }) },
            { label: 'Export', onSelect: () => exportOf(f) },
          ]}>
          <DotsIcon />
        </Menu>
      ) },
  ]

  return (
    <>
      <RuleList
        one="custom format"
        many="custom formats"
        label="Custom Formats"
        rows={formats}
        loading={formatsQ.isPending}
        error={(!formatsQ.data && formatsQ.error) || undefined}
        onRetry={() => void formatsQ.refetch()}
        view={RULE_PAGE_VIEW.formats}
        columns={columns}
        table={TABLE}
        initialSort={{ id: 'name', dir: 'asc' }}
        addLabel="Add Format"
        onAdd={() => setOpen({})}
        onOpen={(id) => setOpen({ id })}
        tools={
          <button type="button" className="icon-btn" aria-label="Import" onClick={() => setImporting(true)}>
            <UploadIcon />
            <Tip>Import</Tip>
          </button>
        }
        bulk={(selected, leave) => (
          <button type="button" className="icon-btn" aria-label="Export" disabled={selected.length === 0} onClick={() => { exportOf(...selected); leave() }}>
            <DownloadIcon />
            <Tip>Export</Tip>
          </button>
        )}
        card={(format, selection) => {
          const conditions = conditionsOf(format)
          return (
            <SettingsCard
              key={format.id}
              selection={selection}
              name={format.name}
              openLabel={`Edit ${format.name}`}
              onOpen={() => setOpen({ id: format.id })}
              actions={[
                { label: `Clone ${format.name}`, icon: <CloneIcon />, onPress: () => setOpen({ cloneId: format.id }) },
                { label: `Export ${format.name}`, icon: <DownloadIcon />, onPress: () => exportOf(format) },
              ]}
              status={{ dot: conditions.length > 0 ? 'active' : 'muted', segments: [plural(conditions.length, 'condition'), ...originSegments(format.origin)] }}
            >
              <span className="card-chips">
                {conditions.map((condition) => (
                  <span key={condition.key} className="card-chip" title={describe(condition)} data-kind={condition.negate ? 'negate' : condition.required ? 'required' : undefined}>
                    <span className="card-chip-text">{conditionTitle(condition)}</span>
                  </span>
                ))}
              </span>
            </SettingsCard>
          )
        }}
      />
      {exporting && <ExportDialog {...exporting} onClose={() => setExporting(undefined)} onCopied={toast} />}
      {importing && (
        <ImportDialog
          kind="custom-formats"
          onClose={() => setImporting(false)}
          onSaved={(message) => { setImporting(false); toast(message) }}
          onFormat={(start) => { setImporting(false); setOpen({ start }) }}
        />
      )}
      {open && (open.id === undefined || editing) && (open.cloneId === undefined || cloning) && (
        <FormatModal
          key={`format-${open.id ?? (open.cloneId ? `copy-${open.cloneId}` : 'new')}`}
          format={editing}
          clone={cloning}
          start={open.start}
          onClose={() => setOpen(null)}
          onSaved={(message) => { setOpen(null); toast(message) }}
        />
      )}
    </>
  )
}
