// What Home shows and in which order: the person's choices, as this browser knows them (`HOME_LAYOUT`).
import { useFollowed } from '../preferences/follow/useFollowed'
import { HOME_LAYOUT, type HomeLayout } from '../storageKeys'
import type { RowKey, ShownRows } from './rowOrder'

/** A tick never writes `customOrder`, and a move never writes `shownRows`. */
export interface HomeChoices {
  /** False until this browser has moss's answer for the person who is signed in. Home then draws no banner and no row,
      because it could be one that the person turned off or put somewhere else. */
  known: boolean
  heroBanner: boolean
  /** The person's own order. Empty is the default order. */
  customOrder: readonly RowKey[]
  /** The rows that the person turned on or off (`isRowShown`). */
  shownRows: ShownRows
}

const NO_ORDER: readonly RowKey[] = []
const NO_CHOICE: ShownRows = {}

export function useHomeLayout(): [HomeChoices, (change: (now: HomeLayout) => HomeLayout) => void] {
  const { choices: mine, known, change } = useFollowed(HOME_LAYOUT)
  return [{
    known,
    heroBanner: mine?.heroBanner ?? true,
    customOrder: mine?.customOrder ?? NO_ORDER,
    shownRows: mine?.shownRows ?? NO_CHOICE,
  }, change]
}
