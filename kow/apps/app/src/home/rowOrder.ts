/** The most ids that moss stores in an order and in the rows that are on or off (`HomePreference`). */
export const MAX_ORDER = 200

/** A row of Home as its place in an order names it: its kind, a colon and its id. Never its name. */
export type RowKey = string
export const rowKey = (row: { kind: 'row' | 'collection' | 'library'; id: string }): RowKey => `${row.kind}:${row.id}`

export const CONTINUE_ROW: RowKey = 'row:continue'

/** What moss accepts of a row. */
export const isRowKey = (raw: unknown): raw is RowKey => typeof raw === 'string' && /^(row|collection|library):[A-Za-z0-9_-]{1,128}$/.test(raw)

/** The rows that the person turned on or off. */
export type ShownRows = Readonly<Record<RowKey, boolean>>

/** Whether Home shows a row. A row that the person did not turn on or off has its default, which is on for every row there is today. */
export const isRowShown = (shownRows: ShownRows, row: RowKey): boolean => shownRows[row] ?? true

/** The rows that are on or off after one is turned on or off. A row that is back at its default is not named. `rows` is every row there is. */
export function showRow(saved: ShownRows, rows: readonly RowKey[], row: RowKey, on: boolean): ShownRows {
  const next = new Map(Object.entries(saved).filter(([id]) => id !== row))
  if (on !== isRowShown({}, row)) next.set(row, on)
  const stored = new Set(bounded([...next.keys()], rows))
  return Object.fromEntries([...next].filter(([id]) => stored.has(id)))
}

/** The order of the rows. `saved` is the person's own order and `rows` is every row there is, in the default order. A row
    that `saved` does not name goes directly after the row that precedes it in the default order; the first row goes
    directly before the row that follows it. The result also has the ids of `saved` that `rows` does not have (a deleted
    library, or one the person lost access to), in their places: the caller skips them. */
export function orderRows(saved: readonly RowKey[], rows: readonly RowKey[]): RowKey[] {
  const order = [...new Set(saved)]
  rows.forEach((row, i) => {
    if (order.includes(row)) return
    const before = rows[i - 1]
    const after = rows.find((next, n) => n > i && order.includes(next))
    const at = before !== undefined ? order.indexOf(before) + 1 : after !== undefined ? order.indexOf(after) : order.length
    order.splice(at, 0, row)
  })
  return order
}

/** The order after one row moved to the place `to` among the rows that are `shown`. Every other row keeps its place, also
    one that is not shown. The result names every row of `rows`. Gives `saved` when nothing moves. */
export function moveRow(saved: readonly RowKey[], rows: readonly RowKey[], shown: ReadonlySet<RowKey>, row: RowKey, to: number): readonly RowKey[] {
  const order = orderRows(saved, rows)
  const visible = order.filter((id) => shown.has(id))
  const from = visible.indexOf(row)
  if (from < 0 || to < 0 || to >= visible.length || to === from) return saved
  const rest = order.filter((id) => id !== row)
  // The row whose place it takes: it goes after that one on its way down, and before it on its way up.
  rest.splice(rest.indexOf(visible[to]!) + (to > from ? 1 : 0), 0, row)
  return bounded(rest, rows)
}

/** As many ids as moss can store. Over the limit, the ids of rows that are gone leave first, the last ones before the others. */
export function bounded(order: readonly RowKey[], rows: readonly RowKey[]): RowKey[] {
  const known = new Set(rows)
  let extra = order.length - MAX_ORDER
  if (extra <= 0) return [...order]
  return order.toReversed().filter((id) => known.has(id) || extra-- <= 0).toReversed().slice(0, MAX_ORDER)
}
