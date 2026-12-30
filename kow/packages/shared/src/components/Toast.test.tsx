import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { ToastProvider, useToast } from '../hooks/useToast'
import { Toast } from './Toast'

afterEach(() => { cleanup(); document.querySelectorAll('dialog').forEach((d) => d.remove()) })

test('a toast inside a dialog moves to the page when the dialog closes', () => {
  const sheet = document.createElement('dialog')
  sheet.setAttribute('open', '')
  const matches = sheet.matches.bind(sheet)
  vi.spyOn(sheet, 'matches').mockImplementation((selector: string) => selector === ':modal' || matches(selector))
  document.body.append(sheet)
  const { container } = render(<Toast message="Added 2 libraries." onClose={() => undefined} />)
  expect(sheet.contains(screen.getByRole('status'))).toBe(true)
  act(() => {
    sheet.removeAttribute('open')
    sheet.remove()
    sheet.dispatchEvent(new Event('close'))
  })
  expect(container.contains(screen.getByRole('status'))).toBe(true)
})

test('the X closes a toast, also one that stays until the next', () => {
  function Say() {
    const toast = useToast()
    return <button type="button" onClick={() => toast('Bug report sent.', { sticky: true })}>Say</button>
  }
  render(<ToastProvider><Say /></ToastProvider>)
  fireEvent.click(screen.getByRole('button', { name: 'Say' }))
  expect(screen.getByText('Bug report sent.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
  expect(screen.queryByText('Bug report sent.')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Dismiss' })).toBeNull()
})
