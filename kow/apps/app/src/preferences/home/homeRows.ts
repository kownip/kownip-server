import { useMemo } from 'react'
import { useQuery } from '@tanstack/react-query'
import { librariesQuery, useAuth } from '@kow/shared'
import { homeScope } from '../../home/homeCopy'
import { useHomeLayout } from '../../home/layout'
import { CONTINUE_ROW, isRowShown, orderRows, rowKey, type RowKey } from '../../home/rowOrder'
import { allRows, rowQuery, shelvesOf, type DeferredRow } from '../../home/useHomeRows'
import { titleCount } from '../../libraries/model'
import { homeCollectionsQuery } from '../../queries/rows'
import { continueQuery } from '../../queries/titles'

/** `library` is the name of the library that a collection is in: two libraries can have a collection of the same name. */
export interface NamedRow { key: RowKey; name: string; kind: DeferredRow['kind']; library?: string; on: boolean }

/** Every row that the person's Home can show, for the settings page: in the default order (`all`) and in the person's order
    (`rows`). `changed`: one of them is off, or is not where it is by default. */
export function useHomeRowList() {
  const [layout, change] = useHomeLayout()
  const libraries = useQuery({ ...librariesQuery(), staleTime: 60_000 })
  const collections = useQuery(homeCollectionsQuery())
  const { customOrder, shownRows } = layout
  const all = useMemo(() => {
    const [inside, places] = [collections.data?.items ?? [], libraries.data?.items ?? []]
    const names = new Map(places.map((l) => [l.id, l.name]))
    const libraryOf = new Map(inside.map((c) => [c.id, names.get(c.library_id)]))
    return allRows(shelvesOf(inside, places)).map((row): NamedRow => ({
      key: rowKey(row), name: row.name, kind: row.kind, library: row.kind === 'collection' ? libraryOf.get(row.id) : undefined,
      on: isRowShown(shownRows, rowKey(row)),
    }))
  }, [collections.data, libraries.data, shownRows])
  const rows = useMemo(() => {
    const byKey = new Map(all.map((row) => [row.key, row]))
    return orderRows(customOrder, [...byKey.keys()]).flatMap((key) => byKey.get(key) ?? [])
  }, [all, customOrder])
  return {
    heroBanner: layout.heroBanner, change, all, rows,
    changed: rows.some((row, i) => row.key !== all[i]!.key || row.on !== isRowShown({}, row.key)),
    pending: !layout.known || libraries.isPending || collections.isPending,
    failed: [libraries, collections].find((q) => q.isLoadingError),
  }
}

/** The rows that have no titles now, so Home hides them. */
export function useEmptyRows(): ReadonlySet<RowKey> {
  const { state } = useAuth()
  const scope = homeScope(state.status === 'signedIn' ? state.user.id : '')
  const { data: added } = useQuery(rowQuery(scope, 'just_added'))
  const { data: rated } = useQuery(rowQuery(scope, 'top_rated'))
  const { data: resuming } = useQuery(continueQuery())
  const { data: libraries } = useQuery({ ...librariesQuery(), staleTime: 60_000 })
  const { data: collections } = useQuery(homeCollectionsQuery())
  return new Set([
    ...(resuming?.items.length === 0 ? [CONTINUE_ROW] : []),
    ...(added?.length === 0 ? ['row:just_added'] : []),
    ...(rated?.length === 0 ? ['row:top_rated'] : []),
    ...(libraries?.items ?? []).filter((l) => titleCount(l) === 0).map((l) => rowKey({ kind: 'library', id: l.id })),
    ...(collections?.items ?? []).filter((c) => c.item_count === 0).map((c) => rowKey({ kind: 'collection', id: c.id })),
  ])
}
