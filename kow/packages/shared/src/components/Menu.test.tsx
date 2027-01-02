import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Menu, type MenuEntry } from './Menu'

afterEach(() => {
  cleanup()
})

const plain: MenuEntry[] = [
  { label: 'Rename', onSelect: () => {} },
  { label: 'Duplicate', onSelect: () => {} },
  'separator',
  { label: 'Remove', onSelect: () => {} },
]

function toggle(label: string, checked: boolean, onSelect = vi.fn()) {
  return { label, checked, onSelect } satisfies MenuEntry
}

function renderMenu(items: MenuEntry[], props: Partial<Parameters<typeof Menu>[0]> = {}) {
  render(
    <Menu
      label="Panel"
      triggerClassName="icon-btn"
      triggerLabel="Open panel"
      items={items}
      {...props}
    >
      <span aria-hidden="true">☰</span>
    </Menu>,
  )
  return { trigger: screen.getByRole('button', { name: 'Open panel' }) }
}

test('keyboard opening can focus the selected item and navigate from it', () => {
  const { trigger } = renderMenu(
    [toggle('First', false), toggle('Current', true), toggle('Next', false)],
    { selection: 'single', focusSelectedOnKeyboardOpen: true },
  )
  fireEvent.click(trigger, { detail: 0 })
  const current = screen.getByRole('menuitemradio', { name: 'Current' })
  expect(current).toHaveFocus()
  fireEvent.keyDown(current, { key: 'ArrowDown' })
  expect(screen.getByRole('menuitemradio', { name: 'Next' })).toHaveFocus()
})

test('outside click and a second trigger click both close, and Escape returns focus', () => {
  const { trigger } = renderMenu(plain)

  fireEvent.click(trigger)
  expect(screen.getByRole('menu', { name: 'Panel' })).toBeInTheDocument()
  fireEvent.click(document.body)
  expect(screen.queryByRole('menu')).toBeNull()

  fireEvent.click(trigger)
  fireEvent.click(trigger)
  expect(screen.queryByRole('menu')).toBeNull()
  expect(trigger).toHaveFocus()

  fireEvent.click(trigger)
  const first = screen.getByRole('menuitem', { name: 'Rename' })
  first.focus()
  fireEvent.keyDown(first, { key: 'Escape' })
  expect(screen.queryByRole('menu')).toBeNull()
  expect(trigger).toHaveFocus()
})

test('arrows cycle, Home and End jump, and Tab closes without stealing focus back', () => {
  const { trigger } = renderMenu(plain)
  trigger.focus()
  fireEvent.keyDown(trigger, { key: 'ArrowDown' })
  const first = screen.getByRole('menuitem', { name: 'Rename' })
  const second = screen.getByRole('menuitem', { name: 'Duplicate' })
  const last = screen.getByRole('menuitem', { name: 'Remove' })

  fireEvent.keyDown(first, { key: 'ArrowDown' })
  expect(second).toHaveFocus()
  fireEvent.keyDown(second, { key: 'ArrowDown' })
  expect(last).toHaveFocus()
  fireEvent.keyDown(last, { key: 'ArrowDown' })
  expect(first).toHaveFocus()
  fireEvent.keyDown(first, { key: 'ArrowUp' })
  expect(last).toHaveFocus()
  fireEvent.keyDown(last, { key: 'End' })
  expect(last).toHaveFocus()
  fireEvent.keyDown(last, { key: 'Home' })
  expect(first).toHaveFocus()

  fireEvent.keyDown(first, { key: 'Tab' })
  expect(screen.queryByRole('menu')).toBeNull()
})

test('a toggle entry in a menu of actions is a menuitemcheckbox with a check mark while on, and no wash', () => {
  const onSelect = vi.fn()
  const { trigger } = renderMenu([
    { label: 'Rename', onSelect: () => {} },
    { label: 'Download overview', toggle: true, checked: true, onSelect },
    { label: 'Show hidden', toggle: true, checked: false, onSelect: () => {} },
  ])
  fireEvent.click(trigger)
  expect(screen.getByRole('menuitem', { name: 'Rename' })).not.toHaveAttribute('aria-checked')
  const on = screen.getByRole('menuitemcheckbox', { name: 'Download overview' })
  expect(on).toHaveAttribute('aria-checked', 'true')
  expect(on).not.toHaveClass('selected')
  expect(on.querySelector('.menu-check')).toHaveAttribute('data-on')
  const off = screen.getByRole('menuitemcheckbox', { name: 'Show hidden' })
  expect(off).toHaveAttribute('aria-checked', 'false')
  expect(off.querySelector('.menu-check')).not.toHaveAttribute('data-on')
  fireEvent.click(on)
  expect(onSelect).toHaveBeenCalledTimes(1)
})

/** A menu whose host renders again with new props, and what `onOpenChange` was told (a new function on each render). */
function hosted(first: Partial<Parameters<typeof Menu>[0]> = {}) {
  const told: boolean[] = []
  const menu = (props: Partial<Parameters<typeof Menu>[0]>) => (
    <Menu label="Panel" triggerClassName="icon-btn" items={plain} onOpenChange={(open) => told.push(open)} {...props}>Open panel</Menu>
  )
  const view = render(menu(first))
  return { told, trigger: screen.getByRole('button', { name: 'Open panel' }), host: (props: Partial<Parameters<typeof Menu>[0]>) => view.rerender(menu(props)) }
}
const isOpen = () => screen.queryByRole('menu') !== null

test('a change of the navigation hint opens and closes the menu and leaves focus alone', () => {
  const { told, trigger, host } = hosted()
  host({ navigationHint: true })
  expect(isOpen()).toBe(true)
  expect(document.body).toHaveFocus()
  host({ navigationHint: false })
  expect(isOpen()).toBe(false)
  expect(told).toEqual([false, true, false])

  // Between two changes the menu is the person's.
  fireEvent.click(trigger)
  host({ navigationHint: false })
  expect(isOpen()).toBe(true)
  host({ navigationHint: true })
  fireEvent.keyDown(screen.getByRole('menu'), { key: 'Escape' })
  expect(trigger).toHaveFocus()
  host({ navigationHint: true })
  expect(isOpen()).toBe(false)

  // No hint is no news.
  fireEvent.click(trigger)
  host({})
  expect(isOpen()).toBe(true)
  expect(told).toEqual([false, true, false, true, false, true])
})

test('a search leaves the entries with the typed words, and Enter takes the first', () => {
  const onSelect = vi.fn()
  const { trigger } = renderMenu(
    [toggle('All Genres', true), 'separator', toggle('Crime', false), toggle('Sci-Fi & Fantasy', false, onSelect), toggle('Science', false)],
    { selection: 'single', search: { label: 'Search genres', none: 'There is no such genre.' } },
  )
  fireEvent.click(trigger)
  const field = screen.getByRole('searchbox', { name: 'Search genres' })
  expect(field).toHaveFocus()
  // Enter alone chooses nothing.
  fireEvent.keyDown(field, { key: 'Enter' })
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(4)
  fireEvent.change(field, { target: { value: 'scifi' } })
  expect(screen.getAllByRole('menuitemradio').map((item) => item.textContent)).toEqual(['Sci-Fi & Fantasy'])
  expect(screen.queryByRole('separator')).toBeNull()
  fireEvent.change(field, { target: { value: 'zzz' } })
  expect(screen.getByRole('status')).toHaveTextContent('There is no such genre.')
  fireEvent.change(field, { target: { value: 'fan sci' } })
  fireEvent.keyDown(field, { key: 'Enter' })
  expect(onSelect).toHaveBeenCalledOnce()
  expect(trigger).toHaveFocus()
  // It opens with the whole list again.
  fireEvent.click(trigger)
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(4)
})

test('the arrows go from the search to the entries and back, and a letter goes on with the search', () => {
  const { trigger } = renderMenu([toggle('First', false), toggle('Second', false)], { selection: 'single', search: { label: 'Search', none: 'None.' } })
  fireEvent.click(trigger)
  const field = screen.getByRole('searchbox')
  fireEvent.keyDown(field, { key: 'ArrowDown' })
  expect(screen.getByRole('menuitemradio', { name: 'First' })).toHaveFocus()
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' })
  expect(field).toHaveFocus()
  fireEvent.keyDown(field, { key: 'ArrowDown' })
  fireEvent.keyDown(document.activeElement!, { key: 's' })
  expect(field).toHaveFocus()
})
