import { useRef } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { useListAfterPage } from './hooks'

function List({ on = true, view = 'list' }: { on?: boolean; view?: string }) {
  const ref = useRef<HTMLUListElement>(null)
  useListAfterPage(ref, on, view)
  return <div className="td"><p data-testid="beside" /><ul key={view} ref={ref} data-testid="list" /></div>
}

const page = document.documentElement
/** The page's height: the window is 1000px high. */
const pageIs = (height: number) => Object.defineProperty(page, 'scrollHeight', { configurable: true, value: height })
const scrollPageTo = (top: number) => { page.scrollTop = top; document.dispatchEvent(new Event('scroll')) }
const realScrollBy = Element.prototype.scrollBy

beforeEach(() => {
  pageIs(1500)
  Object.defineProperty(page, 'clientHeight', { configurable: true, value: 1000 })
  page.scrollTop = 0
  Element.prototype.scrollBy = function (this: Element, to?: ScrollToOptions | number) { this.scrollTop += typeof to === 'object' ? to.top ?? 0 : 0 }
})
afterEach(() => {
  cleanup()
  Element.prototype.scrollBy = realScrollBy
  for (const name of ['scrollHeight', 'clientHeight']) Reflect.deleteProperty(page, name)
})

const wheel = (el: Element, init: WheelEventInit) => {
  const event = new WheelEvent('wheel', { cancelable: true, bubbles: true, ...init })
  el.dispatchEvent(event)
  return event
}

test.each([false, true])('a wheel over the list moves the page to its end, then the list (ultrawide window: %s)', (ultrawide) => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: ultrawide && query.includes('21 / 9'), addEventListener() {}, removeEventListener() {} }))
  const list = render(<List />).getByTestId('list')
  expect(wheel(list, { deltaY: 100 }).defaultPrevented).toBe(true)
  expect([page.scrollTop, list.scrollTop]).toEqual([100, 0])
  wheel(list, { deltaY: 450 })
  expect([page.scrollTop, list.scrollTop]).toEqual([500, 50])
  expect(wheel(list, { deltaY: 100 }).defaultPrevented).toBe(false) // the browser scrolls the list now
  vi.unstubAllGlobals()
})

test('a wheel up takes the list to its top before the page moves, also beside the list', () => {
  const view = render(<List />)
  const list = view.getByTestId('list')
  scrollPageTo(500)
  list.scrollTop = 80
  wheel(view.getByTestId('beside'), { deltaY: -50 })
  expect([page.scrollTop, list.scrollTop]).toEqual([500, 30])
  wheel(list, { deltaY: -50 })
  expect([page.scrollTop, list.scrollTop]).toEqual([480, 0])
})

test('the browser cannot scroll the list until the page is at its end', () => {
  const list = render(<List />).getByTestId('list')
  expect(list).toHaveAttribute('data-held')
  scrollPageTo(500)
  expect(list).not.toHaveAttribute('data-held')
  scrollPageTo(400)
  expect(list).toHaveAttribute('data-held')
})

test('a gesture that the browser already runs is left to it', () => {
  const list = render(<List />).getByTestId('list')
  wheel(list, { deltaY: 100, cancelable: false })
  expect([page.scrollTop, list.scrollTop]).toEqual([0, 0])
})

test('a page at its end stays there when its size changes and when the view changes', () => {
  const view = render(<List />)
  scrollPageTo(500)
  pageIs(1800)
  window.dispatchEvent(new Event('resize'))
  expect(page.scrollTop).toBe(800)
  // The change of size can first show as a scroll.
  pageIs(1900)
  scrollPageTo(790)
  expect(page.scrollTop).toBe(900)
  pageIs(2000)
  view.rerender(<List view="table" />)
  expect(page.scrollTop).toBe(1000)
  expect(view.getByTestId('list')).not.toHaveAttribute('data-held')
})

test('a page that is not at its end, or has nothing to scroll, is not moved by a change of size', () => {
  render(<List />)
  scrollPageTo(300)
  pageIs(1800)
  window.dispatchEvent(new Event('resize'))
  expect(page.scrollTop).toBe(300)
  pageIs(1000)
  scrollPageTo(0)
  pageIs(1500) // the episodes arrive
  window.dispatchEvent(new Event('resize'))
  expect(page.scrollTop).toBe(0)
})

test('off, the list is not held and the page is left alone', () => {
  const view = render(<List />)
  expect(view.getByTestId('list')).toHaveAttribute('data-held')
  view.rerender(<List on={false} />)
  expect(view.getByTestId('list')).not.toHaveAttribute('data-held')
  expect(wheel(view.getByTestId('list'), { deltaY: 100 }).defaultPrevented).toBe(false)
})
