import { afterSilence } from './afterSilence'

/** Calls `ask` every `ms`, the first time after `ms`, until it is answered (its promise resolves), and then `answered`.
    For a server that is away: nothing else tells the page that it is back. The returned call ends it. */
export function untilAnswer(ms: number, ask: () => Promise<unknown>, answered: () => void): () => void {
  let on = true
  let end = () => {}
  const next = () => {
    end = afterSilence(ms, () => {
      ask().then(() => { if (on) { on = false; answered() } }, () => { if (on) next() })
    })
  }
  next()
  return () => { on = false; end() }
}
