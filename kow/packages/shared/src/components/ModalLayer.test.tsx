import { StrictMode, useRef, useState } from 'react'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { Drawer } from './Drawer'
import { Menu } from './Menu'
import { ModalLayer } from './ModalLayer'

afterEach(() => { cleanup(); vi.restoreAllMocks() })

function drawerWithMenu(onClose: () => void) {
  return render(
    <Drawer title="Edit" onClose={onClose}>
      <Menu label="Schedule" triggerClassName="btn" triggerLabel="Schedule" items={[{ label: 'Every hour', onSelect: () => undefined }]}>
        Schedule
      </Menu>
    </Drawer>,
  )
}

test('the drawer is an open native dialog, and a menu inside it draws inside the dialog', () => {
  drawerWithMenu(() => undefined)
  const dialog = screen.getByRole('dialog', { name: 'Edit' })
  expect(dialog.tagName).toBe('DIALOG')
  expect(dialog).toHaveAttribute('open')
  fireEvent.click(screen.getByRole('button', { name: 'Schedule' }))
  // Outside the open modal dialog the page is inert, so the menu must not portal to <body>.
  expect(dialog).toContainElement(screen.getByRole('menu', { name: 'Schedule' }))
})

test('Escape closes an open menu first and the drawer only on the next press', () => {
  const onClose = vi.fn()
  drawerWithMenu(onClose)
  const trigger = screen.getByRole('button', { name: 'Schedule' })
  fireEvent.click(trigger)
  fireEvent.keyDown(trigger, { key: 'Escape' })
  expect(screen.queryByRole('menu')).toBeNull()
  expect(onClose).not.toHaveBeenCalled()
  fireEvent.keyDown(trigger, { key: 'Escape' })
  expect(onClose).toHaveBeenCalledTimes(1)
})

test('focus goes back to the opener, not to the fallback, also when StrictMode mounts the layer twice', () => {
  function Page() {
    const [open, setOpen] = useState(false)
    const heading = useRef<HTMLHeadingElement>(null)
    return (
      <>
        <h1 ref={heading} tabIndex={-1}>Page</h1>
        <button type="button" onClick={() => setOpen(true)}>Open</button>
        {open && <ModalLayer label="Ask" onClose={() => setOpen(false)} fallbackFocus={() => heading.current}>Sure?</ModalLayer>}
      </>
    )
  }
  render(<StrictMode><Page /></StrictMode>)
  const opener = screen.getByRole('button', { name: 'Open' })
  opener.focus()
  fireEvent.click(opener)
  fireEvent.keyDown(screen.getByRole('dialog', { name: 'Ask' }), { key: 'Escape' })
  expect(opener).toHaveFocus()
})

/** A modal whose field is in a scrolling body, in a clipped panel. jsdom has no layout, so each box gets its place here. */
function openOnField(field: { top: number; height: number }, zoom = 1) {
  const body = { top: 900, height: 300 }
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(body.height / zoom)
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const at = this.matches('input') ? field : body
    return new DOMRect(0, at.top, 300, at.height)
  })
  const focus = vi.spyOn(HTMLElement.prototype, 'focus')
  render(
    <ModalLayer label="Edit" onClose={() => undefined}>
      <div data-testid="panel" style={{ overflowY: 'hidden' }}>
        <div data-testid="body" style={{ overflowY: 'auto' }}><input aria-label="Name" data-autofocus="" /></div>
      </div>
    </ModalLayer>,
  )
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveFocus()
  expect(focus.mock.calls).toEqual([[{ preventScroll: true }]])
  expect(screen.getByTestId('panel').scrollTop).toBe(0)
  expect(screen.getByRole('dialog', { name: 'Edit' }).scrollTop).toBe(0)
  return screen.getByTestId('body').scrollTop
}

test('the first focus does not scroll, and a field in view moves nothing', () => {
  expect(openOnField({ top: 950, height: 40 })).toBe(0)
})

test('only the body scrolls to a field below its edge, by the least that shows it', () => {
  expect(openOnField({ top: 1400, height: 40 })).toBe(240)
})

test('a field taller than the body shows its top', () => {
  expect(openOnField({ top: 1000, height: 500 })).toBe(100)
})

test('the body of a zoomed panel scrolls in its own pixels', () => {
  expect(openOnField({ top: 1400, height: 40 }, 1.5)).toBe(160)
})
