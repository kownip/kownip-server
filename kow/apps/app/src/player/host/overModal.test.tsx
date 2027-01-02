import { useRef } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { createPortal } from 'react-dom'

// jsdom has no popovers. Like a browser, this one refuses an element that is not in the page.
const shown = vi.hoisted(() => {
  const open = new Set<Element>()
  HTMLElement.prototype.showPopover = function () {
    if (!this.isConnected) throw new DOMException('disconnected', 'InvalidStateError')
    open.add(this)
  }
  HTMLElement.prototype.hidePopover = function () { open.delete(this) }
  return open
})

import { useOverModal } from './overModal'

beforeEach(() => {
  const matches = HTMLElement.prototype.matches
  vi.spyOn(HTMLElement.prototype, 'matches').mockImplementation(function (this: HTMLElement, selector: string) {
    return selector === ':popover-open' ? shown.has(this) : matches.call(this, selector)
  })
})
afterEach(() => { cleanup(); shown.clear(); vi.restoreAllMocks() })

function Player({ over }: { over: HTMLElement | null }) {
  const root = useRef<HTMLDivElement>(null)
  const controls = useRef<HTMLDivElement>(null)
  useOverModal(root, controls, over)
  return <div ref={root} data-testid="player">{over && createPortal(<div ref={controls} data-testid="controls" />, over)}</div>
}

test('the player and its controls show over a dialog', () => {
  const dialog = document.body.appendChild(document.createElement('dialog'))
  render(<Player over={dialog} />)
  expect([...shown]).toEqual([screen.getByTestId('player'), screen.getByTestId('controls')])
  cleanup()
  dialog.remove()
})

test('a dialog that leaves the page as the player becomes the card is no dialog to show over', () => {
  render(<Player over={document.createElement('dialog')} />)
  expect(shown.size).toBe(0)
})
