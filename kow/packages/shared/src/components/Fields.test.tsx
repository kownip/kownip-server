import { afterEach, expect, test, vi } from 'vitest'
import { useState } from 'react'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Segmented } from './Fields'

afterEach(cleanup)

test('Segmented with icons names each option by its label and shows the icon only', () => {
  const onChange = vi.fn()
  const { container } = render(
    <Segmented label="View" options={['list', 'cards']} labels={{ list: 'List', cards: 'Cards' }}
      icons={{ list: <svg data-testid="list-icon" />, cards: <svg data-testid="cards-icon" /> }} value="list" onChange={onChange} />,
  )
  expect(screen.getByRole('radiogroup', { name: 'View' }).classList.contains('kow-segmented-icons')).toBe(true)
  expect(screen.getByRole<HTMLInputElement>('radio', { name: 'List' }).checked).toBe(true)
  expect(screen.getByTestId('cards-icon')).toBeTruthy()
  expect(container.textContent).toBe('')
  expect(container.querySelector('label[data-option="cards"]')?.getAttribute('title')).toBe('Cards')
  fireEvent.click(screen.getByRole('radio', { name: 'Cards' }))
  expect(onChange).toHaveBeenCalledWith('cards')
})

test('a click moves the choice of a Segmented; a disabled option cannot be chosen', () => {
  function Field() {
    const [value, setValue] = useState('Soft')
    return <Segmented label="Corners" options={['Sharp', 'Soft', 'Round']} disabledOptions={['Round']} value={value} onChange={setValue} />
  }
  render(<Field />)
  const chosen = () => screen.getAllByRole<HTMLInputElement>('radio').filter((radio) => radio.checked).map((radio) => radio.value)
  expect(chosen()).toEqual(['Soft'])
  fireEvent.click(screen.getByText('Sharp'))
  expect(chosen()).toEqual(['Sharp'])
  fireEvent.click(screen.getByText('Round'))
  expect(chosen()).toEqual(['Sharp'])
})
