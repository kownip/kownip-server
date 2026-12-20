import { ApiError } from '@kow/shared'

/** The longest time to retry after the first `preparing` answer. Moss probes in the background for this long. */
export const PREPARE_LIMIT_MS = 5 * 60_000
/** The wait in seconds when a `preparing` answer has no `Retry-After` header. */
export const PREPARE_WAIT_S = 5

export const PREPARING_TEXT = 'Preparing this file for its first play…'
export const PREPARE_TIMEOUT_TEXT = 'This file is taking too long to prepare. Try again later.'

/** The error when the file is still `preparing` after `PREPARE_LIMIT_MS`. */
export class PrepareTimeout extends Error {
  constructor() {
    super(PREPARE_TIMEOUT_TEXT)
    this.name = 'PrepareTimeout'
  }
}

/** The error when `signal` stopped the retries. */
export class PrepareAborted extends Error {
  constructor() {
    super('Stopped')
    this.name = 'PrepareAborted'
  }
}

function wait(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) return reject(new PrepareAborted())
    const stop = () => { window.clearTimeout(t); reject(new PrepareAborted()) }
    const t = window.setTimeout(() => { signal.removeEventListener('abort', stop); resolve() }, ms)
    signal.addEventListener('abort', stop, { once: true })
  })
}

/** Calls `start`. When moss answers 503 `preparing`, calls `onPreparing`, waits `Retry-After` seconds and calls `start`
    again. Stops with `PrepareTimeout` when `PREPARE_LIMIT_MS` has passed since the first `preparing`. When `signal` aborts,
    stops the wait, gives a late answer to `onLate` (moss opened a session for it) and rejects with `PrepareAborted`.
    Other errors pass through. */
export async function startWhenPrepared<T>(start: () => Promise<T>, signal: AbortSignal, onPreparing: () => void, onLate: (result: T) => void): Promise<T> {
  let since: number | undefined
  for (;;) {
    let result: T
    try {
      result = await start()
    } catch (err) {
      if (signal.aborted) throw new PrepareAborted()
      if (!(err instanceof ApiError && err.code === 'preparing')) throw err
      const now = Date.now()
      since ??= now
      if (now - since >= PREPARE_LIMIT_MS) throw new PrepareTimeout()
      onPreparing()
      await wait((err.retryAfter ?? PREPARE_WAIT_S) * 1000, signal)
      continue
    }
    if (signal.aborted) { onLate(result); throw new PrepareAborted() }
    return result
  }
}
