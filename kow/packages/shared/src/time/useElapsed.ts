import { useEffect, useState } from 'react'

/** False until the component has been on the page for `ms`. A loading state that waits for it does not flash before a fast answer. */
export function useElapsed(ms: number): boolean {
  const [elapsed, setElapsed] = useState(false)
  useEffect(() => {
    const id = window.setTimeout(() => setElapsed(true), ms)
    return () => window.clearTimeout(id)
  }, [ms])
  return elapsed
}
