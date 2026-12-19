import { act, cleanup, render } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SCROLL_MARK_MS, useScrollMark } from './useScrollMark'

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { cleanup(); vi.useRealTimers() })

function List() {
  const scrolled = useScrollMark()
  return <ul data-testid="list" onScroll={scrolled} />
}

const scroll = (el: HTMLElement) => act(() => { el.dispatchEvent(new Event('scroll', { bubbles: true })) })
const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })

it('marks the list on a scroll and removes the mark after the delay', () => {
  const list = render(<List />).getByTestId('list')
  expect(list).not.toHaveAttribute('data-scrolling')
  scroll(list)
  expect(list).toHaveAttribute('data-scrolling')
  pass(SCROLL_MARK_MS - 1)
  expect(list).toHaveAttribute('data-scrolling')
  pass(1)
  expect(list).not.toHaveAttribute('data-scrolling')
})

it('counts the delay from the last scroll', () => {
  const list = render(<List />).getByTestId('list')
  scroll(list)
  pass(SCROLL_MARK_MS - 100)
  scroll(list)
  pass(SCROLL_MARK_MS - 100)
  expect(list).toHaveAttribute('data-scrolling')
  pass(100)
  expect(list).not.toHaveAttribute('data-scrolling')
})

it('leaves no timer behind when the component goes', () => {
  const view = render(<List />)
  const list = view.getByTestId('list')
  scroll(list)
  view.unmount()
  expect(vi.getTimerCount()).toBe(0)
})
