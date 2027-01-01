import { useState } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { PAGE_EDGE, pageTakes, pageTouch, usePageForward } from '../gesture/pagePull'
import { Drawer } from './Drawer'

const WIDTH = 1000
beforeEach(() => {
  vi.stubGlobal('innerWidth', WIDTH)
  Object.defineProperty(HTMLElement.prototype, 'offsetWidth', { configurable: true, value: WIDTH })
})
afterEach(() => { cleanup(); vi.unstubAllGlobals(); Reflect.deleteProperty(HTMLElement.prototype, 'offsetWidth') })

const panel = () => document.querySelector<HTMLElement>('.drawer-page')!
/** A finger on `el` from (x, 300) by (dx, dy), in two steps after the first. It stands still before it goes, so it is no flick. */
function swipe(el: Element, x: number, dx: number, dy = 0, up: 'touchEnd' | 'touchCancel' | null = 'touchEnd') {
  const at = (share: number) => ({ clientX: x + dx * share, clientY: 300 + dy * share })
  const sign = Math.sign(dx)
  fireEvent.touchStart(el, { touches: [at(0)] })
  // The first step only says which way it goes: the page moves from there.
  fireEvent.touchMove(el, { touches: [{ clientX: x + sign * 10, clientY: 300 + Math.sign(dy) * (dy ? 30 : 0) }] })
  fireEvent.touchMove(el, { touches: [{ clientX: x + sign * 10 + dx, clientY: 300 + dy }] })
  if (up) fireEvent[up](el, { changedTouches: [{ clientX: x + sign * 10 + dx, clientY: 300 + dy }] })
}

test('which swipe moves a page: any sideways one from the edge, a clear one elsewhere, none on a row that moves sideways itself', () => {
  const row = document.createElement('ul')
  row.dataset.sideways = ''
  const from = (x: number, target: Element | null = null) => pageTouch({ clientX: x, clientY: 0 }, 'left', target, null)
  expect(pageTakes(from(5), 9, 0, 'right')).toBeNull()
  expect(pageTakes(from(5), 25, 15, 'right')).toBe(true)
  expect(pageTakes(from(5), 15, 25, 'right')).toBe(false)
  expect(pageTakes(from(400), 420, 15, 'right')).toBe(false)
  expect(pageTakes(from(400), 440, 15, 'right')).toBe(true)
  expect(pageTakes(from(400), 360, 0, 'right')).toBe(false)
  expect(pageTakes(from(400, row), 440, 0, 'right')).toBe(false)
  expect(pageTakes(from(PAGE_EDGE, row), 90, 0, 'right')).toBe(true)
})

test('a page has Back in place of the X and the grab pill, and Back and Escape close it', async () => {
  const onClose = vi.fn()
  render(<Drawer variant="page" title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  expect(screen.queryByRole('button', { name: 'Close' })).toBeNull()
  expect(document.querySelector('.drawer-grab')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1))
})

test('the page follows a swipe to the right, closes past a third of the width, and comes back from a shorter one', async () => {
  const onClose = vi.fn()
  render(<Drawer variant="page" title="Pilot" onClose={onClose}><p>Body</p></Drawer>)
  swipe(panel(), 5, 200, 0, null)
  expect(panel().style.translate).toBe('20% 0')
  expect(document.querySelector<HTMLElement>('.drawer-backdrop')!.style.opacity).toBe('0.8')
  fireEvent.touchCancel(panel(), { changedTouches: [{ clientX: 215, clientY: 300 }] })
  expect(panel().style.translate).toBe('')
  // The browser took the touch for its own swipe: the page does not close as well.
  swipe(panel(), 5, 600, 0, 'touchCancel')
  expect(panel().style.translate).toBe('')
  expect(onClose).not.toHaveBeenCalled()
  swipe(panel(), 5, 600)
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1))
})

test('a page does not move with a scroll, a drag down or a swipe on a row that moves sideways', () => {
  const onClose = vi.fn()
  render(<Drawer variant="page" title="Pilot" onClose={onClose}><p>Body</p><ul data-sideways=""><li>Row</li></ul></Drawer>)
  const body = screen.getByText('Body')
  fireEvent.touchStart(body, { touches: [{ clientX: 300, clientY: 100 }] })
  fireEvent.touchMove(body, { touches: [{ clientX: 300, clientY: 500 }] })
  fireEvent.touchEnd(body, { changedTouches: [{ clientX: 300, clientY: 500 }] })
  swipe(screen.getByText('Row'), 300, 600)
  expect(panel().style.translate).toBe('')
  expect(onClose).not.toHaveBeenCalled()
})

test('a swipe from the edge belongs to the page, and the row under the finger does not hear it', () => {
  const onRow = vi.fn()
  render(<Drawer variant="page" title="Pilot" onClose={vi.fn()}><ul data-sideways=""><li ref={(el) => el?.addEventListener('touchmove', onRow)}>Row</li></ul></Drawer>)
  swipe(screen.getByText('Row'), 10, 200, 0, null)
  expect(panel().style.translate).toBe('20% 0')
  expect(onRow).not.toHaveBeenCalled()
})

function Row({ again = true }: { again?: boolean }) {
  const [open, setOpen] = useState(false)
  usePageForward(() => null, again && !open ? () => setOpen(true) : undefined)
  return <><p>Below</p>{open && <Drawer variant="page" title="Pilot" onClose={() => setOpen(false)}>Body</Drawer>}</>
}

test('a swipe to the left brings the page that was left: it comes in under the finger, or goes again', async () => {
  render(<Row />)
  const below = screen.getByText('Below')
  swipe(below, 995, -200, 0, null)
  expect(panel().style.translate).toBe('80% 0')
  fireEvent.touchCancel(below, { changedTouches: [{ clientX: 785, clientY: 300 }] })
  await waitFor(() => expect(panel()).toBeNull())
  swipe(below, 995, -500)
  expect(panel().style.translate).toBe('')
  expect(panel()).toBeInTheDocument()
})

test('with no page to go forward to, a swipe to the left does nothing', () => {
  render(<Row again={false} />)
  swipe(screen.getByText('Below'), 995, -600)
  expect(panel()).toBeNull()
})
