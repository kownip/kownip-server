/** Calls `quiet` when `ms` pass and nothing came, for an event that a browser can fail to send. The returned call ends the wait. */
export function afterSilence(ms: number, quiet: () => void): () => void {
  const id = window.setTimeout(quiet, ms)
  return () => window.clearTimeout(id)
}
