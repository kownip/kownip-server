import { useRef } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useTapPress } from './tapPress'

beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { cleanup(); vi.useRealTimers(); document.documentElement.removeAttribute('data-reduced-motion') })

function Logo() {
  const link = useRef<HTMLAnchorElement>(null)
  useTapPress(link, 'b')
  return <a ref={link} href="#/title"><b style={{ transitionProperty: 'scale', transitionDuration: '70ms' }}>Logo</b></a>
}
const setup = () => { render(<Logo />); return screen.getByRole('link') }
const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })
const finger = { isPrimary: true, button: 0, pointerId: 1, pointerType: 'touch', clientX: 50, clientY: 50 }

test('a quick tap goes all the way in, then springs back', () => {
  const logo = setup()
  fireEvent.pointerDown(logo, finger)
  expect(logo).not.toHaveAttribute('data-pressed')
  fireEvent.pointerUp(logo, finger)
  expect(logo).toHaveAttribute('data-pressed')
  pass(200)
  expect(logo).not.toHaveAttribute('data-pressed')
})

test('a finger that rests holds the press until it leaves', () => {
  const logo = setup()
  fireEvent.pointerDown(logo, finger)
  pass(500)
  expect(logo).toHaveAttribute('data-pressed')
  fireEvent.pointerUp(logo, finger)
  expect(logo).not.toHaveAttribute('data-pressed')
})

test('a swipe, and a scroll that takes the finger away, are not a press', () => {
  const logo = setup()
  fireEvent.pointerDown(logo, finger)
  fireEvent.pointerMove(window, { ...finger, clientX: 62 })
  pass(500)
  expect(logo).not.toHaveAttribute('data-pressed')
  fireEvent.pointerUp(logo, finger)
  expect(logo).not.toHaveAttribute('data-pressed')
  fireEvent.pointerDown(logo, finger)
  pass(500)
  fireEvent.pointerCancel(window, finger)
  expect(logo).not.toHaveAttribute('data-pressed')
})

test('with reduced motion nothing is pressed in', () => {
  document.documentElement.setAttribute('data-reduced-motion', '')
  const logo = setup()
  fireEvent.pointerDown(logo, finger)
  fireEvent.pointerUp(logo, finger)
  expect(logo).not.toHaveAttribute('data-pressed')
})
