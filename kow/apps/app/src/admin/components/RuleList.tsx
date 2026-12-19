import type { ReactNode } from 'react'
import { AddIcon, EmptyState, ErrorPanel, SkeletonBar, ViewSwitch, useStored, type StoredKey } from '@kow/shared'
import { DataTable, type DataTableColumn } from './DataTable'
import { AddCard, type CardSelection } from './SettingsCard'
import { SelectTools } from './SelectTools'
import { TableSettingsMenu } from './TableSettingsMenu'
import { Tip, Toolbar, ToolDivider, ToolGroup } from './Toolbar'
import { useTablePrefs, type TablePrefsStore } from './tablePrefs'
import { useRowSelection } from '../hooks/useRowSelection'
import { useWideTable } from '../hooks/useWideTable'
import { byName } from '../pages/acquisitionModel'
import './RuleList.css'

export type RuleListView = 'cards' | 'table'

interface RuleListProps<Row, Id extends string> {
  /** The items in words: "quality profile", "quality profiles". */
  one: string
  many: string
  /** The accessible name of the list or the table. */
  label: string
  rows: Row[]
  loading: boolean
  error?: unknown
  onRetry: () => void
  view: StoredKey<RuleListView>
  columns: DataTableColumn<Row, Id>[]
  table: TablePrefsStore
  initialSort: { id: Id; dir: 'asc' | 'desc' }
  /** One item as a card (a `SettingsCard`). Give it `selection`, so that it can be selected. */
  card: (row: Row, selection: CardSelection | undefined) => ReactNode
  addLabel: string
  onAdd: () => void
  onOpen: (id: string) => void
  /** Buttons of the page in the toolbar, such as Import. Both views have them. */
  tools?: ReactNode
  /** The actions for the selected items (`icon-btn`s with a `Tip`). Select mode is there only with them. `leave` ends it. */
  bulk?: (selected: Row[], leave: () => void) => ReactNode
  /** The way to a first item, under the line that says there is none. */
  firstStep?: ReactNode
}

/** The named rules of a page (quality profiles, custom formats) as cards, as Sonarr and Radarr show them, or as a table
    to compare them. Both views open the same editor and have the same actions. The page keeps its own choice. A window too
    narrow for a table has only the cards: the table's rows would be cards too there. */
export function RuleList<Row extends { id: string; name: string }, Id extends string>({ one, many, label, rows, loading, error, onRetry, view: viewKey, columns, table, initialSort, card, addLabel, onAdd, onOpen, tools, bulk, firstStep }: RuleListProps<Row, Id>) {
  const [chosen, setView] = useStored(viewKey)
  const wide = useWideTable()
  const view = wide ? chosen : 'cards'
  const prefs = useTablePrefs(table)
  const sorted = byName(rows)
  const ids = sorted.map((row) => row.id)
  const select = useRowSelection(ids)
  if (error) return <ErrorPanel error={error} title={`Couldn't load the ${many}`} onRetry={onRetry} />
  const cardSelection = (row: Row): CardSelection | undefined => bulk && {
    selecting: select.selecting,
    selected: select.selection.has(row.id),
    // The table tells its own order; the cards are by name.
    onSelect: (modifiers) => { select.rememberOrder(ids); select.selectRow(row.id, modifiers) },
    onLongPress: () => { select.rememberOrder(ids); select.longPressRow(row.id) },
  }
  return (
    <>
      <Toolbar label={`Actions for ${many}`} lead={<span className="count">{loading ? '' : `${rows.length} ${rows.length === 1 ? one : many}`}</span>}>
        {bulk && (
          <>
            <SelectTools select={select} count={(n) => `${n} ${n === 1 ? one : many}`} all={many}>
              {bulk(sorted.filter((row) => select.selection.has(row.id)), select.leave)}
            </SelectTools>
            <ToolDivider />
          </>
        )}
        {/* The view switch is last, at the right edge: what only the table has comes before it, so the switch does not move. */}
        {(view === 'table' || tools) && (
          <>
            <ToolGroup>
              {view === 'table' && (
                <button type="button" className="icon-btn add-btn" aria-label={addLabel} onClick={onAdd}>
                  <AddIcon />
                  <Tip>{addLabel}</Tip>
                </button>
              )}
              {tools}
              {view === 'table' && <TableSettingsMenu columns={columns} prefs={prefs} />}
            </ToolGroup>
            {wide && <ToolDivider />}
          </>
        )}
        {wide && (
          <ToolGroup>
            <ViewSwitch label={`Show ${many} as`} views={['cards', 'table']} value={view} onChange={setView} />
          </ToolGroup>
        )}
      </Toolbar>
      {view === 'table' ? (
        !loading && rows.length === 0
          ? <EmptyState className="empty" action={firstStep}>{`There are no ${many} yet.`}</EmptyState>
          : <DataTable className="dt-flat rule-table" rows={sorted} columns={columns} rowKey={(row) => row.id} label={label} prefs={prefs} initialSort={initialSort} onRowOpen={onOpen} plainClickOpens loading={loading}
              {...(bulk ? { selectedIds: select.selection, onRowSelect: select.selectRow, onRowLongPress: select.longPressRow, selecting: select.selecting, onOrderChange: select.rememberOrder } : {})} />
      ) : loading ? (
        <ul className="acq-cards" aria-label="Loading">
          {[0, 1, 2].map((index) => (
            <li key={index} className="settings-card">
              <SkeletonBar width={120} />
              <SkeletonBar width="80%" />
            </li>
          ))}
        </ul>
      ) : (
        <ul className="acq-cards" aria-label={label}>
          {sorted.map((row) => card(row, cardSelection(row)))}
          <AddCard label={addLabel} icon={<AddIcon />} onPress={onAdd} />
          {rows.length === 0 && firstStep && <li className="rule-first">{firstStep}</li>}
        </ul>
      )}
    </>
  )
}
