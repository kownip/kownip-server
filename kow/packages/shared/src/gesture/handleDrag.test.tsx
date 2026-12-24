import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { scrollAtEdge, useHandleDrag } from './handleDrag'

const onMove = vi.fn()
const onEnd = vi.fn()
const outer = vi.fn()
function List() {
  const { held, handle } = useHandleDrag<string>({ onMove, onEnd, scroller: () => null })
  return <div>{['a', 'b'].map((id) => <button key={id} data-held={held === id} {...handle(id)}>{id}</button>)}</div>
}
const press = (id: string, pointerId = 1, over = {}) => fireEvent.pointerDown(screen.getByText(id), { pointerId, button: 0, clientX: 5, clientY: 10, ...over })
const at = (y: number, id = 'a', pointerId = 1) => fireEvent.pointerMove(screen.getByText(id), { pointerId, clientX: 5, clientY: y })

beforeEach(() => { vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame'] }); document.body.addEventListener('keydown', outer); render(<List />) })
afterEach(() => { cleanup(); document.body.removeEventListener('keydown', outer); vi.useRealTimers(); vi.clearAllMocks() })

test('a drag reports the pointer once a frame, and the drop once', () => {
  press('a')
  expect(screen.getByText('a')).toHaveAttribute('data-held', 'true')
  at(20); at(30); at(40)
  expect(onMove).not.toHaveBeenCalled()
  act(() => { vi.advanceTimersToNextFrame() })
  expect(onMove).toHaveBeenCalledTimes(1)
  expect(onMove).toHaveBeenLastCalledWith('a', expect.objectContaining({ y: 40 }))
  fireEvent.pointerUp(screen.getByText('a'), { pointerId: 1, clientY: 55 })
  // The browser reports the lost capture after the pointer is up.
  fireEvent.lostPointerCapture(screen.getByText('a'), { pointerId: 1 })
  expect(onEnd.mock.calls).toEqual([['a', expect.objectContaining({ y: 55 }), true]])
  act(() => { vi.advanceTimersToNextFrame() })
  expect(onMove).toHaveBeenCalledTimes(1)
})

test('Escape, or a scroll that the browser takes over, ends the drag without a drop', () => {
  press('a')
  fireEvent.keyDown(screen.getByText('a'), { key: 'Escape' })
  expect(onEnd).toHaveBeenLastCalledWith('a', expect.anything(), false)
  expect(outer).not.toHaveBeenCalled()
  press('b')
  fireEvent.pointerCancel(screen.getByText('b'), { pointerId: 1 })
  expect(onEnd).toHaveBeenLastCalledWith('b', expect.anything(), false)
  expect(onEnd).toHaveBeenCalledTimes(2)
})

test('a second finger and the other mouse buttons drag nothing', () => {
  press('a')
  press('b', 2)
  expect(screen.getByText('b')).toHaveAttribute('data-held', 'false')
  fireEvent.pointerUp(screen.getByText('b'), { pointerId: 2 })
  expect(onEnd).not.toHaveBeenCalled()
  fireEvent.pointerUp(screen.getByText('a'), { pointerId: 1 })
  press('b', 3, { button: 2 })
  expect(screen.getByText('b')).toHaveAttribute('data-held', 'false')
})

test('a pointer near an edge scrolls the scroller that way, faster nearer to the edge', () => {
  const box = document.createElement('div')
  box.getBoundingClientRect = () => ({ top: 100, bottom: 500 }) as DOMRect
  const by = vi.fn()
  box.scrollBy = by as typeof box.scrollBy
  expect(scrollAtEdge(box, 300)).toBe(false)
  expect(by).not.toHaveBeenCalled()
  expect(scrollAtEdge(box, 100)).toBe(true)
  scrollAtEdge(box, 464)
  scrollAtEdge(box, 900)
  expect(by.mock.calls.map(([to]) => (to as ScrollToOptions).top)).toEqual([-14, 7, 14])
})

test('the scroll stops when the end of the list is well in view', () => {
  const box = document.createElement('div')
  box.getBoundingClientRect = () => ({ top: 0, bottom: 900 }) as DOMRect
  box.scrollBy = vi.fn() as typeof box.scrollBy
  const list = document.createElement('ol')
  list.getBoundingClientRect = () => ({ top: 200, bottom: 1400 }) as DOMRect
  expect(scrollAtEdge(box, 5, list)).toBe(false)
  expect(scrollAtEdge(box, 895, list)).toBe(true)
  list.getBoundingClientRect = () => ({ top: -500, bottom: 700 }) as DOMRect
  expect(scrollAtEdge(box, 5, list)).toBe(true)
  expect(scrollAtEdge(box, 895, list)).toBe(false)
})
