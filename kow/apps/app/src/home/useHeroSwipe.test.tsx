import { useEffect, useRef } from 'react'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { useHeroSwipe } from './heroSwipe'

const onStep = vi.fn()
const open = vi.fn()
let duration = '0.38s'
let turnNow: (direction: number) => boolean
beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  onStep.mockClear()
  open.mockClear()
  duration = '0.38s'
  vi.spyOn(window, 'getComputedStyle').mockImplementation(() => ({ transitionProperty: 'translate', transitionDuration: duration, transitionDelay: '0s' }) as CSSStyleDeclaration)
})
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers() })

function Track({ page }: { page: string }) {
  const hero = useRef<HTMLElement>(null)
  const turn = useHeroSwipe(hero, { enabled: true, hasPrevious: true, hasNext: true, pageKey: page, onStep })
  useEffect(() => { turnNow = turn }, [turn])
  return <section ref={hero}><div className="ph-track"><button type="button" onClick={open}>Title</button></div></section>
}

function setup() {
  const view = render(<Track page="1" />)
  const hero = view.container.querySelector('section')!
  Object.defineProperty(hero, 'offsetWidth', { value: 400 })
  const button = view.getByRole('button', { hidden: true })
  const swipe = () => {
    const at = (clientX: number) => ({ pointerId: 1, isPrimary: true, pointerType: 'touch', clientX, clientY: 100 })
    fireEvent.pointerDown(button, at(300))
    fireEvent.pointerMove(button, at(250))
    fireEvent.pointerMove(button, at(100))
    fireEvent.pointerUp(button, at(100))
  }
  return { ...view, hero, button, swipe }
}

test('a swipe turns the page once the track has slid, and does not press what is under the finger', () => {
  const { button, swipe } = setup()
  swipe()
  fireEvent.click(button)
  expect(open).not.toHaveBeenCalled()
  vi.advanceTimersByTime(380)
  expect(onStep).not.toHaveBeenCalled()
  vi.advanceTimersByTime(50)
  expect(onStep).toHaveBeenCalledTimes(1)
  expect(onStep).toHaveBeenCalledWith(1)
  fireEvent.click(button)
  expect(open).toHaveBeenCalledTimes(1)
})

test('a hero removed while its page slides does not step', () => {
  const { swipe, unmount } = setup()
  swipe()
  unmount()
  vi.advanceTimersByTime(2000)
  expect(onStep).not.toHaveBeenCalled()
  expect(vi.getTimerCount()).toBe(0)
})

test('a page that changes another way ends the turn, and the next swipe works', () => {
  const { swipe, rerender } = setup()
  swipe()
  rerender(<Track page="2" />)
  vi.advanceTimersByTime(2000)
  expect(onStep).not.toHaveBeenCalled()
  swipe()
  vi.advanceTimersByTime(2000)
  expect(onStep).toHaveBeenCalledTimes(1)
})

test('with no slide the page changes at once, and the click that ends the drag still presses nothing', async () => {
  duration = '0s'
  const { button, swipe, rerender } = setup()
  swipe()
  await Promise.resolve()
  expect(onStep).toHaveBeenCalledTimes(1)
  rerender(<Track page="2" />)
  fireEvent.click(button)
  expect(open).not.toHaveBeenCalled()
})

const finger = (clientX: number, pointerId = 1) => ({ pointerId, isPrimary: true, pointerType: 'touch', clientX, clientY: 100 })
const drag = (hero: HTMLElement) => hero.style.getPropertyValue('--hero-drag')

test.each([
  ['the last finger leaves the screen', () => fireEvent.touchEnd(window, { touches: [] })],
  ['iOS takes the touch', () => fireEvent.touchCancel(window, { touches: [] })],
  ['the capture is lost', (hero: HTMLElement) => fireEvent.lostPointerCapture(hero)],
  ['the app loses the focus', () => fireEvent.blur(window)],
])('a drag whose release never comes goes back when %s, and the next swipe works', (_, end) => {
  const { hero, button, swipe } = setup()
  fireEvent.pointerDown(button, finger(100))
  fireEvent.pointerMove(button, finger(154))
  expect(drag(hero)).toBe('54px')
  end(hero)
  expect(drag(hero)).toBe('')
  expect(hero).not.toHaveAttribute('data-hero-dragging')
  swipe()
  vi.advanceTimersByTime(2000)
  expect(onStep).toHaveBeenCalledTimes(1)
})

test('a new touch ends a drag that never ended', () => {
  const { hero, button } = setup()
  fireEvent.pointerDown(button, finger(100))
  fireEvent.pointerMove(button, finger(154))
  fireEvent.pointerDown(button, finger(300, 2))
  expect(drag(hero)).toBe('')
  fireEvent.pointerMove(button, finger(100, 2))
  fireEvent.pointerUp(button, finger(100, 2))
  vi.advanceTimersByTime(2000)
  expect(onStep).toHaveBeenCalledTimes(1)
})

test('a turn that shows the same page again leaves the page in its place', () => {
  const { hero, swipe } = setup()
  swipe()
  expect(drag(hero)).toBe('-400px')
  act(() => { vi.advanceTimersByTime(2000) })
  expect(onStep).toHaveBeenCalledTimes(1)
  expect(drag(hero)).toBe('')
  expect(hero).not.toHaveAttribute('data-hero-turning')
})

test('the page does not turn by itself under a finger', () => {
  const { hero, button } = setup()
  fireEvent.pointerDown(button, finger(100))
  expect(turnNow(1)).toBe(false)
  expect(drag(hero)).toBe('')
  fireEvent.pointerUp(button, finger(100))
  expect(turnNow(1)).toBe(true)
})

test('a drag goes on when the hero takes the touch from the button under the finger', () => {
  const { hero, button } = setup()
  fireEvent.pointerDown(button, finger(100))
  fireEvent.pointerMove(button, finger(130))
  fireEvent.lostPointerCapture(button)
  fireEvent.pointerMove(button, finger(154))
  expect(drag(hero)).toBe('54px')
})
