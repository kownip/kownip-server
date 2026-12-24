import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { GearIcon } from '@kow/shared'
import { FormSections } from './ModalForm'

beforeEach(() => { vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: () => {}, removeEventListener: () => {} })) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('on a phone the sections are the tabs of a folder, and one with an error is marked', () => {
  const onChange = vi.fn()
  const { container } = render(<FormSections label="Library settings" value="general" onChange={onChange} sections={[
    { id: 'general', title: 'General', icon: GearIcon, content: <p>Name</p> },
    { id: 'folders', title: 'Folders', icon: GearIcon, invalid: true, content: <p>Root folder</p> },
  ]} />)
  expect(container.querySelector('.kow-folder')).toBeInTheDocument()
  expect(screen.getByRole('tab', { name: /General/ })).toHaveAttribute('aria-selected', 'true')
  const folders = screen.getByRole('tab', { name: /Folders/ })
  expect(folders.querySelector('[data-invalid]') ?? (folders.hasAttribute('data-invalid') ? folders : null)).not.toBeNull()
  fireEvent.click(folders)
  expect(onChange).toHaveBeenCalledWith('folders')
})

test('a turn of the phone keeps what a section holds', () => {
  let phone = true
  const heard = new Set<() => void>()
  vi.stubGlobal('matchMedia', (query: string) => ({ get matches() { return phone && query.includes('max-width') }, media: query, addEventListener: (_: string, f: () => void) => heard.add(f), removeEventListener: (_: string, f: () => void) => heard.delete(f) }))
  const { container } = render(<FormSections label="Library settings" value="general" onChange={() => {}} aside={<p>Card</p>} sections={[
    { id: 'general', title: 'General', icon: GearIcon, content: <input aria-label="Name" /> },
    { id: 'folders', title: 'Folders', icon: GearIcon, content: <p>Root folder</p> },
  ]} />)
  const name = screen.getByLabelText('Name')
  fireEvent.change(name, { target: { value: 'Films' } })
  for (const upright of [false, true]) {
    act(() => { phone = upright; heard.forEach((f) => f()) })
    expect(!!container.querySelector('.kow-folder')).toBe(upright)
    expect(screen.getByLabelText('Name')).toBe(name)
  }
  expect(name).toHaveValue('Films')
})
