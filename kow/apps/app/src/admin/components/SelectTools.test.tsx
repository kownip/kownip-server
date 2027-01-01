import { afterEach, expect, test } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { SelectTools } from './SelectTools'
import { Toolbar } from './Toolbar'
import { useRowSelection } from '../hooks/useRowSelection'

afterEach(cleanup)

const word = (n: number) => `${n} ${n === 1 ? 'row' : 'rows'}`

function Page({ ids }: { ids: string[] }) {
  const select = useRowSelection(ids)
  return (
    <>
      <Toolbar label="Row actions">
        <SelectTools select={select} count={word} all="rows">
          <button type="button">Remove</button>
        </SelectTools>
      </Toolbar>
      <output>{[...select.selection].join()}</output>
    </>
  )
}

const names = () => within(screen.getByRole('toolbar')).getAllByRole('button').map((b) => b.getAttribute('aria-label') ?? b.textContent)
const button = (name: string) => screen.getByRole('button', { name })

test('the select-mode button becomes the X in place and keeps focus, and select all ends the group of actions', () => {
  render(<Page ids={['a', 'b']} />)
  const mode = button('Select Mode')
  expect(names()).toEqual(['Select Mode'])
  expect(mode).not.toHaveAttribute('data-swap')
  mode.focus()
  fireEvent.click(mode)
  expect(names()).toEqual(['Remove', 'Select All 2 rows', 'Leave Select Mode'])
  expect(button('Leave Select Mode')).toBe(mode)
  expect(mode).toHaveFocus()
  expect(mode).toHaveAttribute('data-swap')
  fireEvent.click(button('Select All 2 rows'))
  expect(screen.getByRole('status')).toHaveTextContent('a,b')
  expect(button('Deselect All 2 rows')).toHaveAttribute('aria-pressed', 'true')
  fireEvent.click(mode)
  expect(button('Select Mode')).toBe(mode)
  expect(mode).toHaveFocus()
  expect(screen.getByRole('status')).toBeEmptyDOMElement()
})

test('Escape leaves the mode, and the mode can be left when no row is left', () => {
  const { rerender } = render(<Page ids={['a']} />)
  fireEvent.click(button('Select Mode'))
  fireEvent.keyDown(window, { key: 'Escape' })
  expect(names()).toEqual(['Select Mode'])
  fireEvent.click(button('Select Mode'))
  rerender(<Page ids={[]} />)
  expect(button('Select All rows')).toBeDisabled()
  fireEvent.click(button('Leave Select Mode'))
  expect(button('Select Mode')).toBeDisabled()
})
