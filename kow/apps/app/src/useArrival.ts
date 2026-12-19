import { useEffect, useState } from 'react'

/** The item each kind of bar had, and when that bar went away (not yet: it is still on the page). */
const last = new Map<string, { item: string | null; gone: number }>()

/** A bar that each page draws for itself (the top nav, the phone's tab bar) is a new one after a move to another page, so it has
    no old glass to fade from. This is true for a bar that takes the place of one with another item chosen, so that it can let its
    glass fade in (`data-arrived`); it is false on the first load. `item` is the chosen item. */
export function useArrival(bar: string, item: string | null): boolean {
  const [arrived] = useState(() => {
    const was = last.get(bar)
    return !!was && was.item !== item && Date.now() - was.gone < 1000
  })
  useEffect(() => {
    const now = { item, gone: Infinity }
    last.set(bar, now)
    return () => { now.gone = Date.now() }
  }, [bar, item])
  return arrived
}
