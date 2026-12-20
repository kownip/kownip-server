import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ApiError } from '@kow/shared'
import { PREPARE_LIMIT_MS, PREPARE_TIMEOUT_TEXT, PrepareAborted, PrepareTimeout, startWhenPrepared } from './preparing'

const preparing = (retryAfter?: number) => new ApiError(503, 'preparing', 'Preparing', undefined, retryAfter)

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { vi.useRealTimers() })

it('sends the request again after Retry-After, then gives the answer', async () => {
  const start = vi.fn().mockRejectedValueOnce(preparing(7)).mockResolvedValueOnce('ok')
  const onPreparing = vi.fn()
  const done = startWhenPrepared(start, new AbortController().signal, onPreparing, () => {})
  await vi.advanceTimersByTimeAsync(0)
  expect(onPreparing).toHaveBeenCalledTimes(1)
  expect(start).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(6999)
  expect(start).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(1)
  expect(start).toHaveBeenCalledTimes(2)
  await expect(done).resolves.toBe('ok')
})

it('waits 5 seconds when there is no Retry-After header', async () => {
  const start = vi.fn().mockRejectedValueOnce(preparing()).mockResolvedValueOnce('ok')
  const done = startWhenPrepared(start, new AbortController().signal, () => {}, () => {})
  await vi.advanceTimersByTimeAsync(4999)
  expect(start).toHaveBeenCalledTimes(1)
  await vi.advanceTimersByTimeAsync(1)
  await expect(done).resolves.toBe('ok')
})

it('stops the retries when the signal aborts', async () => {
  const start = vi.fn().mockRejectedValue(preparing(5))
  const stop = new AbortController()
  const done = startWhenPrepared(start, stop.signal, () => {}, () => {})
  const caught = done.catch((e: unknown) => e)
  await vi.advanceTimersByTimeAsync(1000)
  stop.abort()
  expect(await caught).toBeInstanceOf(PrepareAborted)
  await vi.advanceTimersByTimeAsync(60_000)
  expect(start).toHaveBeenCalledTimes(1)
})

it('hands an answer that comes after the signal aborts to onLate', async () => {
  let answer!: (v: string) => void
  const stop = new AbortController()
  const late = vi.fn()
  const done = startWhenPrepared(() => new Promise<string>((r) => { answer = r }), stop.signal, () => {}, late)
  stop.abort()
  answer('late')
  await expect(done).rejects.toBeInstanceOf(PrepareAborted)
  expect(late).toHaveBeenCalledExactlyOnceWith('late')
})

it('fails after 5 minutes of preparing', async () => {
  const start = vi.fn().mockRejectedValue(preparing(5))
  const done = startWhenPrepared(start, new AbortController().signal, () => {}, () => {})
  const caught = done.catch((e: unknown) => e)
  await vi.advanceTimersByTimeAsync(PREPARE_LIMIT_MS)
  const err = await caught
  expect(err).toBeInstanceOf(PrepareTimeout)
  expect((err as Error).message).toBe(PREPARE_TIMEOUT_TEXT)
  expect(start).toHaveBeenCalledTimes(PREPARE_LIMIT_MS / 5000 + 1)
})

it('passes other errors through', async () => {
  const other = new ApiError(500, 'internal', 'boom')
  await expect(startWhenPrepared(() => Promise.reject(other), new AbortController().signal, () => {}, () => {})).rejects.toBe(other)
})
