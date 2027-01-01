import { act, cleanup, fireEvent, render, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { SwipeRow, type SwipeChoices, type SwipeHand } from './SwipeRow'

afterEach(cleanup)

const choice = (label: string) => ({ label, icon: <svg />, tone: 'accent' as const, run: vi.fn() })

function setup(choices: SwipeChoices) {
  const open = vi.fn()
  const { container } = render(<ul><SwipeRow choices={choices}><button type="button" onClick={open}>Episode</button></SwipeRow></ul>)
  const row = container.querySelector('li')!
  Object.defineProperty(row, 'offsetWidth', { value: 360 })
  const swipe = (path: Array<[number, number]>) => {
    const [x0, y0] = path[0]!
    fireEvent.touchStart(row, { touches: [{ clientX: x0, clientY: y0 }] })
    for (const [x, y] of path.slice(1)) fireEvent.touchMove(row, { touches: [{ clientX: x, clientY: y }] })
    const [x1, y1] = path.at(-1)!
    fireEvent.touchEnd(row, { changedTouches: [{ clientX: x1, clientY: y1 }] })
    fireEvent.click(within(row).getByText('Episode'))
  }
  return { open, swipe }
}

test('a long swipe right runs the long action', () => {
  const c = { rightShort: choice('Play'), rightLong: choice('From Start') }
  const { swipe } = setup(c)
  swipe([[20, 100], [35, 100], [120, 100], [260, 100]])
  expect(c.rightLong.run).toHaveBeenCalledOnce()
  expect(c.rightShort.run).not.toHaveBeenCalled()
})

test('a vertical move scrolls: nothing runs, and a plain tap still opens the row', () => {
  const c = { leftShort: choice('Watched') }
  const { open, swipe } = setup(c)
  swipe([[300, 100], [298, 130], [200, 140]])
  expect(c.leftShort.run).not.toHaveBeenCalled()
  expect(open).toHaveBeenCalledOnce()
})

test('a pull released short of the first stage runs nothing', () => {
  const c = { leftShort: choice('Watched') }
  const { swipe } = setup(c)
  swipe([[300, 100], [285, 100], [250, 100]])
  expect(c.leftShort.run).not.toHaveBeenCalled()
})

test('the strip stays until the row is home, and a row removed before that leaves no timer', () => {
  vi.useFakeTimers()
  vi.spyOn(window, 'getComputedStyle').mockImplementation(() => ({ transitionProperty: 'translate', transitionDuration: '0.38s', transitionDelay: '0s' }) as CSSStyleDeclaration)
  const { container, unmount } = render(<ul><SwipeRow choices={{ leftShort: choice('Watched') }}>Episode</SwipeRow></ul>)
  const row = container.querySelector('li')!
  const pull = () => {
    fireEvent.touchStart(row, { touches: [{ clientX: 300, clientY: 100 }] })
    fireEvent.touchMove(row, { touches: [{ clientX: 200, clientY: 100 }] })
  }
  const letGo = () => fireEvent.touchEnd(row, { changedTouches: [{ clientX: 200, clientY: 100 }] })
  const strip = () => row.querySelector('.sw-under')
  const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })
  pull(); letGo()
  pass(300)
  expect(strip()).not.toBeNull()
  // A second pull before the row is home keeps the strip until its own release has ended.
  pull()
  pass(1000)
  expect(strip()).not.toBeNull()
  letGo()
  pass(500)
  expect(strip()).toBeNull()
  pull(); letGo()
  unmount()
  expect(vi.getTimerCount()).toBe(0)
  vi.restoreAllMocks()
  vi.useRealTimers()
})

test('a hand swipes the row as a finger does: release runs the action it reached, cancel runs none', () => {
  const c = { leftShort: choice('Watched'), leftLong: choice('Search') }
  const hand: { current: SwipeHand | null } = { current: null }
  const { container } = render(<ul><SwipeRow choices={c} hand={hand}>Episode</SwipeRow></ul>)
  Object.defineProperty(container.querySelector('li')!, 'offsetWidth', { value: 360 })
  act(() => { hand.current!.pull(-100); hand.current!.cancel() })
  expect(c.leftShort.run).not.toHaveBeenCalled()
  act(() => { hand.current!.pull(-100); hand.current!.release() })
  expect(c.leftShort.run).toHaveBeenCalledOnce()
  act(() => { hand.current!.pull(-100); hand.current!.pull(-240); hand.current!.release() })
  expect(c.leftLong.run).toHaveBeenCalledOnce()
})
