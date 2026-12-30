import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, renderHook } from '@testing-library/react'
import { untilAnswer } from './untilAnswer'
import { useBrief } from './useBrief'
import { useDebounced } from './useDebounced'
import { useElapsed } from './useElapsed'

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { vi.useRealTimers() })
const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })

test('a question is repeated until it is answered, and not after that', async () => {
  let up = false
  const ask = vi.fn(() => (up ? Promise.resolve() : Promise.reject(new Error('away'))))
  const answered = vi.fn()
  untilAnswer(100, ask, answered)
  expect(ask).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(350)
  expect([ask.mock.calls.length, answered.mock.calls.length]).toEqual([3, 0])
  up = true
  await vi.advanceTimersByTimeAsync(500)
  expect([ask.mock.calls.length, answered.mock.calls.length]).toEqual([4, 1])
  untilAnswer(100, ask, answered)()
  await vi.advanceTimersByTimeAsync(500)
  expect([ask.mock.calls.length, answered.mock.calls.length]).toEqual([4, 1])
})

test('a debounced value follows when it has stood still, and a new value restarts the wait', () => {
  const { result, rerender } = renderHook(({ q }) => useDebounced(q, 100), { initialProps: { q: 'a' } })
  rerender({ q: 'ab' })
  pass(80)
  rerender({ q: 'abc' })
  pass(80)
  expect(result.current).toBe('a')
  pass(20)
  expect(result.current).toBe('abc')
})

test('a brief state clears itself, and a new value gets the whole time', () => {
  const { result } = renderHook(() => useBrief<string>(100))
  act(() => result.current[1]('one'))
  pass(80)
  act(() => result.current[1]('two'))
  pass(80)
  expect(result.current[0]).toBe('two')
  pass(20)
  expect(result.current[0]).toBeUndefined()
})

test('a wait is over after its time, and not before', () => {
  const { result } = renderHook(() => useElapsed(300))
  pass(299)
  expect(result.current).toBe(false)
  pass(1)
  expect(result.current).toBe(true)
})
