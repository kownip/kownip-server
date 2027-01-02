import { useEffect } from 'react'
import { useQueryClient, type QueryClient, type QueryKey } from '@tanstack/react-query'
import { librariesQuery } from '@kow/shared'
import { MAX_ROW, type Title } from './model'
import { MAX_SHELVES, saveHomeCopy, type HomeCopy, type SavedHero } from './homeCopy'
import { DEFERRED_ROW_KEY, HOME_ROWS, allRows, deferredRowKey, resumeCard, shelvesOf } from './useHomeRows'
import { heroReadyKey, savedHero, type ReadyHero } from './heroReady'
import { isRowShown, orderRows, rowKey, type RowKey, type ShownRows } from './rowOrder'
import { homeCollectionsQuery } from '../queries/rows'
import { continueKeys } from '../queries/titles'
import type { ContinueItem } from '../queries/titleCalls'

/** How long the Home queries are quiet before the copy is written, so a whole load is one write. */
const SETTLE_MS = 300

const WATCHED = new Set<unknown>(['row', DEFERRED_ROW_KEY[0], homeCollectionsQuery().queryKey[0], librariesQuery().queryKey[0], 'home-hero-ready'])
/** The queries whose answers make the copy. Series pages have a Continue watching query of their own (a longer key). */
const watched = (key: QueryKey) => WATCHED.has(key[0]) || (key[0] === continueKeys.all[0] && key.length === 1)

/** What Home has now, from answers that came from moss this visit, or nothing while a query is loading or one that Home
    asked for, the libraries or the collections have not answered: a visit that failed keeps the copy it found. The copy has
    the shelves that Home shows. One that cannot hold all of them keeps those at the top of the person's own order (`order`). */
function collect(client: QueryClient, scope: string, order: readonly RowKey[], shownRows: ShownRows): Omit<HomeCopy, 'v' | 'at'> | undefined {
  if (client.isFetching({ predicate: (query) => watched(query.queryKey) })) return undefined
  const fresh = <T>(key: QueryKey): T | undefined => {
    const state = client.getQueryState<T>(key)
    return state?.status === 'success' && state.dataUpdatedAt > 0 ? state.data : undefined
  }
  // Home does not ask for a row that is off or far down the page.
  const asked = (key: QueryKey) => {
    const state = client.getQueryState(key)
    return !!state && (state.fetchStatus === 'paused' || state.dataUpdatedAt > 0 || state.errorUpdateCount > 0)
  }
  const fixed = HOME_ROWS.filter((row) => asked(['row', row.id])).map((row) => [row.id, fresh<Title[]>(['row', row.id])] as const)
  const libraries = fresh<{ items: { id: string; name: string }[] }>(librariesQuery().queryKey)
  const collections = fresh<{ items: { id: string; name: string }[] }>(homeCollectionsQuery().queryKey)
  const list = fresh<{ items: ContinueItem[] }>(continueKeys.all)
  if (!libraries || !collections || (!list && asked(continueKeys.all)) || fixed.some(([, items]) => !items)) return undefined
  const cards = list?.items.map(resumeCard)
  const firstRow = fixed.find(([, items]) => items!.length)?.[1] ?? []
  const heroes = Object.fromEntries([...(cards ?? []), ...firstRow.slice(0, MAX_ROW)].flatMap((t): [string, SavedHero][] => {
    const hero = fresh<ReadyHero>(heroReadyKey(t.kind, t.id))
    return hero ? [[`${t.kind}:${t.id}`, savedHero(hero)]] : []
  }))
  const all = new Map(shelvesOf(collections.items, libraries.items).map((shelf) => [rowKey(shelf), shelf]))
  const top = orderRows(order, allRows([...all.values()]).map(rowKey)).filter((key) => all.has(key) && isRowShown(shownRows, key)).slice(0, MAX_SHELVES)
  return {
    fixed: Object.fromEntries(fixed.map(([id, items]) => [id, items!.slice(0, MAX_ROW)])),
    shelves: [...all].filter(([key]) => top.includes(key)).map(([, shelf]) => shelf),
    continue: cards,
    heroes,
    deferred: Object.fromEntries(top.flatMap((key) => {
      const items = fresh<Title[]>(deferredRowKey(scope, all.get(key)!))
      return items?.length ? [[key, items.slice(0, MAX_ROW)]] : []
    })),
  }
}

/** Saves the copy of Home once its queries have settled, and again when they settle after a change. */
export function useSaveHomeCopy(scope: string, order: readonly RowKey[], shownRows: ShownRows) {
  const client = useQueryClient()
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const settle = () => {
      clearTimeout(timer)
      timer = setTimeout(() => {
        const now = collect(client, scope, order, shownRows)
        if (now) saveHomeCopy(scope, now)
      }, SETTLE_MS)
    }
    settle()
    const stop = client.getQueryCache().subscribe((event) => {
      if (event.type === 'updated' && (event.action.type === 'success' || event.action.type === 'error') && watched(event.query.queryKey)) settle()
    })
    return () => { stop(); clearTimeout(timer) }
  }, [client, order, scope, shownRows])
}
