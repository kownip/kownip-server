import { ErrorPanel, SkeletonBar } from '@kow/shared'
import { useHomeLayout } from '../../home/layout'
import { moveRow, orderRows } from '../../home/rowOrder'
import { SortableList } from '../SortableList'
import { useEmptyRows, useHomeRowList, type NamedRow } from './homeRows'

const KINDS: Partial<Record<NamedRow['kind'], string>> = { collection: 'Collection', library: 'Library' }

/** Home's rows in the person's own order, under Row order while Custom is chosen. */
export function RowOrderList() {
  const [{ rowOrder }] = useHomeLayout()
  return rowOrder === 'custom' ? <CustomRows /> : null
}

const noteOf = (row: NamedRow, empty: boolean) =>
  [row.library ? `Collection in ${row.library}` : KINDS[row.kind], empty && 'No titles now, so Home hides it'].filter(Boolean).join(' · ')

function CustomRows() {
  const { all, custom, standard, change, pending, failed } = useHomeRowList()
  const empty = useEmptyRows()
  if (failed) return <ErrorPanel error={failed.error} title="Couldn't load your rows" onRetry={() => void failed.refetch()} />
  if (pending) return <div className="ro-list" aria-busy="true">{Array.from({ length: 4 }, (_, i) => <div key={i} className="ro-row"><SkeletonBar width={`${36 - i * 5}%`} /></div>)}</div>
  const keys = all.map((row) => row.key)
  const shown = new Set(custom.map((row) => row.key))
  return (
    <SortableList
      label="Order of the Rows on Home"
      rows={custom.map((row) => ({ key: row.key, name: row.name, note: noteOf(row, empty.has(row.key)) }))}
      onPlace={(key, place) => change((now) => {
        const saved = now.customOrder ?? []
        // Counted from the newest order, so that fast moves add up.
        const from = orderRows(saved, keys).filter((id) => shown.has(id)).indexOf(key)
        return { customOrder: [...moveRow(saved, keys, shown, key, place(from))] }
      })}
      // The order of the rows that show can be the default order while another row is somewhere else: then there is nothing to reset.
      onReset={custom.some((row, i) => row.key !== standard[i]!.key) ? () => change(() => ({ customOrder: [] })) : undefined}
    />
  )
}
