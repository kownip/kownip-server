import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, test, vi } from 'vitest'
import { SaveBar } from './SaveBar'

afterEach(cleanup)

const show = (over: Partial<Parameters<typeof SaveBar>[0]> = {}) => {
  const onDiscard = vi.fn()
  render(<MemoryRouter><SaveBar dirty={false} pending={false} onDiscard={onDiscard} {...over} /></MemoryRouter>)
  return onDiscard
}
/** Whether the page lets go of itself without a question. */
const leaves = () => window.dispatchEvent(new Event('beforeunload', { cancelable: true }))

test('with no changes there is no bar and no question, and an "always" bar is off', () => {
  show()
  expect(screen.queryByRole('button')).toBeNull()
  expect(leaves()).toBe(true)
  cleanup()
  show({ always: true })
  for (const name of ['Discard', 'Save']) expect(screen.getByRole('button', { name })).toBeDisabled()
})

test('with changes the bar works and leaving asks; while they are saved it does not', () => {
  const onDiscard = show({ dirty: true, error: 'That name is taken.' })
  expect(screen.getByRole('alert')).toHaveTextContent('That name is taken.')
  expect(leaves()).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Discard' }))
  expect(onDiscard).toHaveBeenCalledOnce()
  cleanup()
  show({ dirty: true, pending: true })
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled()
  expect(leaves()).toBe(true)
})
