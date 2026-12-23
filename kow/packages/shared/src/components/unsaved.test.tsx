import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it, vi } from 'vitest'
import { Drawer, DrawerCancel } from './Drawer'
import { Preview } from './Preview'
import { useChanged } from './unsaved'

afterEach(cleanup)

const onClose = vi.fn()
afterEach(() => onClose.mockReset())

function Form({ panel: Panel }: { panel: 'drawer' | 'preview' }) {
  const [name, setName] = useState('Films')
  const props = { title: 'Edit library', onClose, unsaved: useChanged({ name }), footer: <DrawerCancel /> }
  const field = <input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
  return Panel === 'drawer' ? <Drawer variant="modal" {...props}>{field}</Drawer> : <Preview {...props}>{field}</Preview>
}
const setUp = (panel: 'drawer' | 'preview') => render(<MemoryRouter><Form panel={panel} /></MemoryRouter>)
const type = (value: string) => fireEvent.change(screen.getByLabelText('Name'), { target: { value } })
const question = () => screen.queryByText('Discard your changes?')
const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }))

const WAYS: [string, () => void][] = [
  ['the X', () => press('Close')],
  ['Cancel', () => press('Cancel')],
  ['Escape', () => fireEvent.keyDown(screen.getByLabelText('Name'), { key: 'Escape' })],
  ['the Android back gesture', () => fireEvent(document.querySelector('dialog')!, new Event('cancel', { cancelable: true }))],
  ['the backdrop', () => {
    const backdrop = document.querySelector('.drawer-backdrop, .preview-backdrop')!
    fireEvent.pointerDown(backdrop)
    fireEvent.click(backdrop)
  }],
]

for (const panel of ['drawer', 'preview'] as const) {
  it.each(WAYS)(`a ${panel} with a typed change asks before it closes by %s`, (_name, close) => {
    setUp(panel)
    type('Movies')
    close()
    expect(onClose).not.toHaveBeenCalled()
    press('Keep editing')
    expect(question()).toBeNull()
    expect(screen.getByLabelText('Name')).toHaveValue('Movies')
    close()
    press('Discard')
    expect(onClose).toHaveBeenCalledTimes(1)
  })

  it.each(WAYS)(`an untouched ${panel} closes at once by %s`, (_name, close) => {
    setUp(panel)
    close()
    expect(question()).toBeNull()
    expect(onClose).toHaveBeenCalledTimes(1)
  })
}

it('a change that is taken back is no change', () => {
  setUp('drawer')
  type('Movies')
  type('Films')
  press('Close')
  expect(onClose).toHaveBeenCalledTimes(1)
})

it('Escape on the question keeps the form', () => {
  setUp('drawer')
  type('Movies')
  press('Close')
  fireEvent.keyDown(question()!, { key: 'Escape' })
  expect(question()).toBeNull()
  expect(onClose).not.toHaveBeenCalled()
})
