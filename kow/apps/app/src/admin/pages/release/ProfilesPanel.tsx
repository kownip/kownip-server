import { useState } from 'react'
import { CloneIcon, DotsIcon, DownloadIcon, LayersIcon, Menu, UploadIcon, useToast } from '@kow/shared'
import { useCustomFormats } from '../../api/queries/formats'
import { useLibraries } from '../../api/queries/libraries'
import { useAcquisitionDefaults, useLibraryProfiles, useQualities, useQualityProfiles, type QualityProfile } from '../../api/queries/qualities'
import type { DataTableColumn } from '../../components/DataTable'
import { ProfileModal } from '../../components/ProfileModal'
import { RuleList } from '../../components/RuleList'
import { ExportDialog, ImportDialog, type RuleExport } from '../../components/RuleTransfer'
import { PresetsDialog } from '../../components/RulePresets'
import { SettingsCard, TipChip } from '../../components/SettingsCard'
import { originSegments } from '../../components/originSegments'
import { localStorageTablePrefs } from '../../components/tablePrefs'
import { Tip } from '../../components/Toolbar'
import { ADMIN_TABLES, RULE_PAGE_VIEW } from '../../storageKeys'
import { cardChips, cardStatus, fromProfile } from '../acquisitionModel'
import { originTip, originWords } from '../rulePresetModel'
import { plural } from '../ruleFileModel'

const CUTOFF_TIP = 'Upgrade until this quality is met or exceeded.'
const TABLE = localStorageTablePrefs(ADMIN_TABLES.profiles)

/** What the editor is open for: a new profile, a copy of one (`cloneId`), or one profile by id. */
type Open = { id?: string; cloneId?: string } | null
type ColumnId = 'name' | 'qualities' | 'cutoff' | 'upgrades' | 'min' | 'until' | 'formats' | 'used' | 'origin' | 'act'

/** The quality profiles, with their editor. */
export function ProfilesPanel() {
  const toast = useToast()
  const qualitiesQ = useQualities()
  const profilesQ = useQualityProfiles()
  const formatsQ = useCustomFormats()
  const defaultsQ = useAcquisitionDefaults()
  const librariesQ = useLibraries()
  const libraryProfilesQ = useLibraryProfiles()
  const [open, setOpen] = useState<Open>(null)
  const [exporting, setExporting] = useState<RuleExport>()
  const [importing, setImporting] = useState(false)
  const [presets, setPresets] = useState(false)
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set())

  const qualities = qualitiesQ.data?.items ?? []
  const profiles = profilesQ.data?.items ?? []
  const nameOf = (key: string) => qualities.find((q) => q.key === key)?.name ?? key
  const editing = profiles.find((p) => p.id === open?.id)
  const cloning = profiles.find((p) => p.id === open?.cloneId)
  const exportOf = (...chosen: QualityProfile[]) =>
    setExporting({ kind: 'quality-profiles', name: chosen.length === 1 ? chosen[0]!.name : plural(chosen.length, 'quality-profiles'), ids: chosen.map((p) => p.id) })
  const allowed = (profile: QualityProfile) => cardChips(fromProfile(profile), nameOf, true).chips
  /** The default of the server, and the libraries whose default it is. */
  const usedBy = (profile: QualityProfile) => [
    ...(defaultsQ.data?.profile_id === profile.id ? ['Server Default'] : []),
    ...(libraryProfilesQ.data?.items ?? [])
      .filter((entry) => entry.profile_id === profile.id)
      .map((entry) => librariesQ.data?.items.find((library) => library.id === entry.library_id)?.name ?? 'A library'),
  ].join(', ')

  const columns: DataTableColumn<QualityProfile, ColumnId>[] = [
    { id: 'name', header: 'Name', hideable: false, label: false, minWidth: 190, cellClassName: 'name', cellTitle: (p) => p.name, sortValue: (p) => p.name.toLowerCase(), render: (p) => <span className="nm">{p.name}</span> },
    { id: 'qualities', header: 'Qualities', defaultWidth: 300, minWidth: 110, cellClassName: 'dim', headerTitle: 'The qualities it accepts, best first', sortValue: (p) => p.items.reduce((sum, item) => sum + (item.allowed ? item.qualities.length : 0), 0),
      render: (p) => <span className="rule-text">{allowed(p).map((chip) => chip.label).join(', ') || 'None'}</span>,
      cellTitle: (p) => allowed(p).map((chip) => (chip.members.length ? `${chip.label} (${chip.members.join(', ')})` : chip.label)).join(', ') },
    { id: 'cutoff', header: 'Upgrade Until', defaultWidth: 130, minWidth: 126, cellClassName: 'dim', sortValue: (p) => cardStatus(fromProfile(p), nameOf).cutoff, render: (p) => <span className="rule-text">{cardStatus(fromProfile(p), nameOf).cutoff ?? '—'}</span> },
    { id: 'upgrades', header: 'Upgrades', defaultWidth: 92, minWidth: 84, cellClassName: 'dim', sortValue: (p) => (p.upgrade_allowed ? 0 : 1), render: (p) => (p.upgrade_allowed ? 'On' : 'Off') },
    { id: 'min', header: 'Min Score', numeric: true, defaultWidth: 96, minWidth: 84, cellClassName: 'dim', headerTitle: 'A release below this score is refused', sortValue: (p) => p.formats?.min ?? 0, render: (p) => (p.formats?.min ?? 0).toLocaleString('en-GB') },
    { id: 'until', header: 'Until Score', numeric: true, defaultWidth: 100, minWidth: 90, cellClassName: 'dim', headerTitle: 'A file with this score is not upgraded. None: no limit', sortValue: (p) => p.formats?.cutoff ?? 0, render: (p) => (p.formats?.cutoff ? p.formats.cutoff.toLocaleString('en-GB') : 'None') },
    { id: 'formats', header: 'Formats', numeric: true, defaultWidth: 84, minWidth: 74, cellClassName: 'dim', headerTitle: 'The custom formats it scores', sortValue: (p) => (p.scores ?? []).length, render: (p) => (p.scores ?? []).length },
    { id: 'used', header: 'Default for', defaultWidth: 170, minWidth: 124, cellClassName: 'dim', headerTitle: 'The server or the libraries whose default it is', sortValue: (p) => usedBy(p) || undefined, render: (p) => <span className="rule-text">{usedBy(p) || '—'}</span>, cellTitle: (p) => usedBy(p) || undefined },
    { id: 'origin', header: 'From', defaultWidth: 180, minWidth: 124, cellClassName: 'dim', headerTitle: 'The guide it was added from', sortValue: (p) => originWords(p.origin).join() || undefined, render: (p) => <span className="rule-text">{originWords(p.origin).join(', ') || '—'}</span>, cellTitle: (p) => originTip(p.origin) },
    { id: 'act', header: 'Actions', headerHidden: true, hideable: false, resizable: false, label: false, defaultWidth: 44, cellClassName: 'act', pinned: 'right',
      render: (p) => (
        <Menu label={`Actions for ${p.name}`} triggerClassName="icon-btn row-menu" triggerLabel={`Actions for ${p.name}`}
          items={[
            { label: 'Edit', onSelect: () => setOpen({ id: p.id }) },
            { label: 'Clone', onSelect: () => setOpen({ cloneId: p.id }) },
            { label: 'Export', onSelect: () => exportOf(p) },
          ]}>
          <DotsIcon />
        </Menu>
      ) },
  ]

  return (
    <>
      <RuleList
        one="quality profile"
        many="quality profiles"
        label="Quality Profiles"
        rows={profiles}
        loading={qualitiesQ.isPending || profilesQ.isPending}
        error={(!qualitiesQ.data && qualitiesQ.error) || (!profilesQ.data && profilesQ.error) || undefined}
        onRetry={() => { void qualitiesQ.refetch(); void profilesQ.refetch() }}
        view={RULE_PAGE_VIEW.profiles}
        columns={columns}
        table={TABLE}
        initialSort={{ id: 'name', dir: 'asc' }}
        addLabel="Add Profile"
        onAdd={() => setOpen({})}
        onOpen={(id) => setOpen({ id })}
        tools={
          <>
            <button type="button" className="icon-btn" aria-label="Presets" onClick={() => setPresets(true)}>
              <LayersIcon />
              <Tip>Presets</Tip>
            </button>
            <button type="button" className="icon-btn" aria-label="Import" onClick={() => setImporting(true)}>
              <UploadIcon />
              <Tip>Import</Tip>
            </button>
          </>
        }
        firstStep={<button type="button" className="btn" onClick={() => setPresets(true)}>Start From a Preset</button>}
        bulk={(selected, leave) => (
          <button type="button" className="icon-btn" aria-label="Export" disabled={selected.length === 0} onClick={() => { exportOf(...selected); leave() }}>
            <DownloadIcon />
            <Tip>Export</Tip>
          </button>
        )}
        card={(profile, selection) => {
          const draft = fromProfile(profile)
          const status = cardStatus(draft, nameOf)
          const { chips, hidden } = cardChips(draft, nameOf, expanded.has(profile.id))
          return (
            <SettingsCard
              key={profile.id}
              selection={selection}
              name={profile.name}
              openLabel={`Edit ${profile.name}`}
              onOpen={() => setOpen({ id: profile.id })}
              actions={[
                { label: `Clone ${profile.name}`, icon: <CloneIcon />, onPress: () => setOpen({ cloneId: profile.id }) },
                { label: `Export ${profile.name}`, icon: <DownloadIcon />, onPress: () => exportOf(profile) },
              ]}
              status={{
                dot: status.active ? 'active' : 'muted',
                segments: [status.upgrades, status.cutoff ? <>Cutoff <strong>{status.cutoff}</strong></> : null, ...originSegments(profile.origin)],
              }}
            >
              <span className="card-chips">
                {chips.length === 0 && <span className="card-empty">No quality is allowed.</span>}
                {chips.map((chip) => chip.members.length > 0 ? (
                  <TipChip key={chip.key} label={chip.label} count={chip.members.length} members={chip.members} cutoff={chip.cutoff} title={chip.cutoff ? CUTOFF_TIP : undefined} />
                ) : (
                  <span key={chip.key} className="card-chip" data-cutoff={chip.cutoff || undefined} title={chip.cutoff ? CUTOFF_TIP : undefined}>
                    <span className="card-chip-text">{chip.label}</span>
                  </span>
                ))}
                {hidden > 0 && (
                  <button type="button" className="card-more" onClick={() => setExpanded(new Set(expanded).add(profile.id))}>Show {hidden} more</button>
                )}
              </span>
            </SettingsCard>
          )
        }}
      />
      {exporting && <ExportDialog {...exporting} onClose={() => setExporting(undefined)} onCopied={toast} />}
      {importing && <ImportDialog kind="quality-profiles" onClose={() => setImporting(false)} onSaved={(message) => { setImporting(false); toast(message) }} />}
      {presets && <PresetsDialog onClose={() => setPresets(false)} onSaved={(message) => { setPresets(false); toast(message) }} />}
      {open && (open.id === undefined || editing) && (open.cloneId === undefined || cloning) && (
        <ProfileModal
          key={`profile-${open.id ?? (open.cloneId ? `copy-${open.cloneId}` : 'new')}`}
          profile={editing}
          clone={cloning}
          qualities={qualities}
          formats={formatsQ.data?.items ?? []}
          onClose={() => setOpen(null)}
          onSaved={(message) => { setOpen(null); toast(message) }}
        />
      )}
    </>
  )
}
