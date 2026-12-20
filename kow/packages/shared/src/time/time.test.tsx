import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, renderHook } from '@testing-library/react'
import { useBrief } from './useBrief'
import { useDebounced } from './useDebounced'

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { vi.useRealTimers() })
const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })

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
