import { useState } from 'react'
import { afterEach, expect, test } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { LineTabs } from './LineTabs'

afterEach(cleanup)

function Page() {
  const [value, setValue] = useState('queue')
  return <LineTabs label="Views" prefix="dl" tabs={[{ id: 'queue', label: 'Queue' }, { id: 'history', label: 'History' }]} value={value} onChange={setValue} />
}

test('a click chooses a tab: it alone is selected, and is the one Tab reaches', () => {
  render(<Page />)
  const tab = (name: string) => screen.getByRole('tab', { name })
  expect(tab('Queue')).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(tab('History'))
  expect(screen.getAllByRole('tab', { selected: true })).toEqual([tab('History')])
  expect(tab('History').tabIndex).toBe(0)
  expect(tab('Queue').tabIndex).toBe(-1)
})

test('the arrow keys move the focus and do not choose', () => {
  render(<Page />)
  screen.getByRole('tab', { name: 'Queue' }).focus()
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
  expect(screen.getByRole('tab', { name: 'History' })).toHaveFocus()
  expect(screen.getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')
})
