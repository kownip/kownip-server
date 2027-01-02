import { ErrorPanel, SkeletonBar } from '@kow/shared'
import { CONTINUE_ROW, moveRow, orderRows, showRow, type RowKey } from '../../home/rowOrder'
import { PickCount, SortableList } from '../SortableList'
import { useEmptyRows, useHomeRowList, type NamedRow } from './homeRows'

/** What each of moss's rows says about itself. Every row has a line, so that a tick does not change its height. */
const ABOUT: Record<RowKey, string> = {
  [CONTINUE_ROW]: 'Titles you started and did not finish',
  'row:just_added': 'The newest titles you can see',
  'row:top_rated': 'The highest rated titles you can see',
}
const EMPTY = 'No titles now, so Home hides it'

function noteOf(row: NamedRow, empty: boolean) {
  const hides = row.on && empty
  if (row.key === CONTINUE_ROW && !row.on) return 'kownip still keeps your place in each title'
  if (row.kind === 'row') return hides ? EMPTY : ABOUT[row.key]
  const about = row.kind === 'library' ? 'Library' : row.library ? `Collection in ${row.library}` : 'Collection'
  return hides ? `${about} · ${EMPTY}` : about
}

/** How many of the rows are on. */
export function HomeRowCount() {
  const { rows, pending, failed } = useHomeRowList()
  return !pending && !failed && <PickCount on={rows.filter((row) => row.on).length} of={rows.length} />
}

/** Every row that Home can show, in the person's order. A tick says whether it shows, and a row that is off keeps its place. */
export function HomeRowList() {
  const { all, rows, changed, change, pending, failed } = useHomeRowList()
  const empty = useEmptyRows()
  if (failed) return <ErrorPanel error={failed.error} title="Couldn't load your rows" onRetry={() => void failed.refetch()} />
  if (pending) return <div className="ro-list" aria-busy="true">{Array.from({ length: 4 }, (_, i) => <div key={i} className="ro-row"><SkeletonBar width={`${36 - i * 5}%`} /></div>)}</div>
  const keys = all.map((row) => row.key)
  const known = new Set(keys)
  return (
    <SortableList
      label="Rows of Home"
      rows={rows.map((row) => ({
        key: row.key, name: row.name, note: noteOf(row, empty.has(row.key)),
        pick: { label: `${row.name} on Home`, on: row.on, disabled: false, onChange: (on) => change((now) => ({ shownRows: showRow(now.shownRows ?? {}, keys, row.key, on) })) },
      }))}
      onPlace={(key, place) => change((now) => {
        const saved = now.customOrder ?? []
        // Counted from the newest order, so that fast moves add up.
        const from = orderRows(saved, keys).filter((id) => known.has(id)).indexOf(key)
        return { customOrder: [...moveRow(saved, keys, known, key, place(from))] }
      })}
      onReset={changed ? () => change(() => ({ customOrder: [], shownRows: {} })) : undefined}
      resetSaid="Home has its first rows and order."
    />
  )
}
