import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { useArrival } from './useArrival'

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { cleanup(); vi.useRealTimers() })

function Bar({ bar, item }: { bar: string; item: string | null }) {
  return <output>{String(useArrival(bar, item))}</output>
}
const arrived = () => screen.getByRole('status').textContent

test('the first bar just has its glass; the bar of another page lets it fade in', () => {
  // Each key is another page with its own bar, as after a click on a tab.
  const { rerender } = render(<Bar key="home" bar="a" item="home" />)
  expect(arrived()).toBe('false')
  rerender(<Bar key="library" bar="a" item="library" />)
  expect(arrived()).toBe('true')
})

test('the glass does not fade in when the item is the same, or when the last bar went long ago', () => {
  const { rerender, unmount } = render(<Bar key="home" bar="b" item="home" />)
  rerender(<Bar key="title" bar="b" item="home" />)
  expect(arrived()).toBe('false')
  unmount()
  vi.advanceTimersByTime(5000)
  render(<Bar bar="b" item="library" />)
  expect(arrived()).toBe('false')
})
