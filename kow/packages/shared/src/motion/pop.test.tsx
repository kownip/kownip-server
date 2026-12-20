import { afterEach, expect, test } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Menu } from '../components/Menu'
import { growFrom } from './pop'

afterEach(() => {
  cleanup()
  Reflect.deleteProperty(HTMLElement.prototype, 'getAnimations')
})

const menu = () => document.querySelector<HTMLElement>('.menu')
const draw = () => {
  render(<Menu label="Panel" triggerClassName="icon-btn" items={[{ label: 'Rename', onSelect: () => {} }]}>Open</Menu>)
  return screen.getByRole('button', { name: 'Open' })
}

test('a closed menu stays until its fade ends, and is no menu on its way', () => {
  Object.defineProperty(HTMLElement.prototype, 'getAnimations', { configurable: true, value: () => [{}] })
  const trigger = draw()
  fireEvent.click(trigger)
  Object.assign(menu()!.style, { transitionProperty: 'opacity', transitionDuration: '150ms' })
  fireEvent.click(trigger)
  expect(screen.queryByRole('menu')).toBeNull()
  expect(menu()).toHaveAttribute('data-closing')
  expect(menu()).toHaveAttribute('inert')
  act(() => { menu()!.dispatchEvent(Object.assign(new Event('transitionend', { bubbles: true }), { propertyName: 'opacity' })) })
  expect(menu()).toBeNull()
})

test('a menu that is opened again on its way out stays', () => {
  Object.defineProperty(HTMLElement.prototype, 'getAnimations', { configurable: true, value: () => [{}] })
  const trigger = draw()
  fireEvent.click(trigger)
  Object.assign(menu()!.style, { transitionProperty: 'opacity', transitionDuration: '150ms' })
  const first = menu()
  fireEvent.click(trigger)
  fireEvent.click(trigger)
  act(() => { first!.dispatchEvent(Object.assign(new Event('transitionend', { bubbles: true }), { propertyName: 'opacity' })) })
  expect(screen.getByRole('menu')).toBe(first)
  expect(first).not.toHaveAttribute('data-closing')
})

test('a menu that does not move goes at once', () => {
  const trigger = draw()
  fireEvent.click(trigger)
  fireEvent.click(trigger)
  expect(menu()).toBeNull()
})

test('a panel grows out of the middle of its trigger, on the side of it', () => {
  const panel = document.createElement('div')
  Object.defineProperties(panel, { offsetWidth: { value: 200 }, offsetHeight: { value: 300 } })
  const trigger = document.createElement('button')
  trigger.getBoundingClientRect = () => new DOMRect(260, 100, 40, 40)
  growFrom(panel, trigger, { left: 100, top: 148 })
  expect(panel.style.transformOrigin).toBe('180px 0px')
  growFrom(panel, trigger, { left: 280, top: -208 }) // above it, and pushed aside by the edge
  expect(panel.style.transformOrigin).toBe('0px 300px')
})
