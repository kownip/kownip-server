import { useEffect, useState } from 'react'

/** A state that clears itself `ms` after it was set, such as the "Saved" stamp of a row. A new value restarts the wait. */
export function useBrief<T>(ms = 2200): [T | undefined, (value: T | undefined) => void] {
  const [value, setValue] = useState<T>()
  useEffect(() => {
    if (value === undefined) return
    const id = window.setTimeout(() => setValue(undefined), ms)
    return () => window.clearTimeout(id)
  }, [value, ms])
  return [value, setValue]
}
