import { useRef } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useTabLens } from './useTabLens'

const opened = vi.fn()

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame', 'performance'] })
  // Three tabs of 100px beside each other: jsdom has no layout.
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(100)
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(48)
  vi.spyOn(HTMLElement.prototype, 'offsetLeft', 'get').mockImplementation(function (this: HTMLElement) { return Number(this.dataset.left ?? 0) })
})
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); opened.mockReset() })

function Bar({ at }: { at: string }) {
  const nav = useRef<HTMLElement>(null)
  const glass = useRef<HTMLDivElement>(null)
  useTabLens(nav, glass)
  return (
    <nav ref={nav}>
      <ul className="side-rail-list">
        {['a', 'b', 'c'].map((name, i) => (
          <li key={name}><a href={`#${name}`} data-to={name} data-left={i * 100} aria-current={at === name ? 'page' : undefined} onClick={(e) => { e.preventDefault(); opened(name) }}>{name}</a></li>
        ))}
      </ul>
      <div ref={glass} aria-hidden="true" data-testid="lens" />
    </nav>
  )
}
const link = (name: string) => screen.getByRole('link', { name })
const finger = (type: 'pointerDown' | 'pointerMove' | 'pointerUp' | 'pointerCancel', el: HTMLElement, clientX: number) =>
  fireEvent[type](el, { pointerId: 1, isPrimary: true, button: 0, clientX })
const moving = () => screen.getByRole('navigation').dataset.lens === 'moving'

const at = () => Number(/translate\((-?[\d.]+)px/.exec(screen.getByTestId('lens').style.transform)?.[1])

test('the glass goes to a finger as it comes down, follows it, and letting go opens the tab under it, once', () => {
  const { rerender } = render(<Bar at="a" />)
  finger('pointerDown', link('c'), 250)
  expect(moving()).toBe(true)
  expect(at()).toBe(0) // it sets out from its own tab
  expect(screen.getByTestId('lens').childElementCount).toBe(1)
  vi.advanceTimersByTime(600)
  expect(at()).toBeCloseTo(200, 0)
  finger('pointerMove', link('c'), 120) // between two tabs: it stands under the finger, not on a tab
  vi.advanceTimersByTime(150)
  expect(Math.abs(at() - 70)).toBeLessThan(4)
  expect(opened).not.toHaveBeenCalled()
  finger('pointerUp', link('c'), 120)
  expect(opened.mock.calls).toEqual([['b']])
  rerender(<Bar at="b" />)
  vi.advanceTimersByTime(1200)
  expect(moving()).toBe(false)
  expect(screen.getByTestId('lens').childElementCount).toBe(0)
})

test('a quick tap opens the tab that was touched', () => {
  render(<Bar at="a" />)
  finger('pointerDown', link('b'), 150)
  finger('pointerUp', link('b'), 150)
  expect(opened.mock.calls).toEqual([['b']])
})

test('a fast flick opens the tab under the finger where it was let go', () => {
  render(<Bar at="a" />)
  finger('pointerDown', link('a'), 50)
  finger('pointerUp', link('a'), 260) // before a frame was drawn
  expect(opened.mock.calls).toEqual([['c']])
})

test('a cancelled press opens nothing and the glass goes back', () => {
  render(<Bar at="a" />)
  finger('pointerDown', link('b'), 150)
  vi.advanceTimersByTime(300)
  finger('pointerCancel', link('b'), 150)
  vi.advanceTimersByTime(1500)
  expect(opened).not.toHaveBeenCalled()
  expect(moving()).toBe(false)
})

test('the bar of the page that opens goes on with the lens, and a page that does not open gives it back', () => {
  const first = render(<Bar at="a" />)
  fireEvent.click(link('b'))
  expect(moving()).toBe(true)
  vi.advanceTimersByTime(50)
  first.unmount()
  render(<Bar at="a" />)
  expect(moving()).toBe(true)
  vi.advanceTimersByTime(4000)
  expect(moving()).toBe(false)
})
