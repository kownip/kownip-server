import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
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
