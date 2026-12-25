// Changes to a list in the cache that show at once and can be taken back.
export interface Items<T> { items: T[] }

export const without = <T>(list: Items<T> | undefined, drop: (item: T) => boolean) => list && { ...list, items: list.items.filter((item) => !drop(item)) }

/** `now` with the items that are `mine` as they were in `before`, each in its old place. Other changes since then stay. */
export function putBack<T>(now: Items<T> | undefined, before: Items<T> | undefined, mine: (item: T) => boolean): Items<T> | undefined {
  if (!now || !before) return now
  const items = now.items.filter((item) => !mine(item))
  before.items.forEach((item, at) => { if (mine(item)) items.splice(at, 0, item) })
  return { ...now, items }
}
