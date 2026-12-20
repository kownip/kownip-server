import { afterEach, expect, test } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { KeyList } from './KeyList'
import { keyNames } from './heldKeys'

afterEach(cleanup)

const caps = () => [...document.querySelectorAll('.keycap')].map((cap) => cap.textContent)
const pressed = () => [...document.querySelectorAll('.keycap[data-pressed]')].map((cap) => cap.textContent)

test('each key is a cap of its own, and the words between them are not', () => {
  render(<KeyList keys={[['G then H', 'home'], ['← →', 'move'], ['Space / K', 'play'], ['/', 'search'], ['⇧Tab', 'back']]} />)
  expect(caps()).toEqual(['G', 'H', '←', '→', 'Space', 'K', '/', '⇧Tab'])
  expect(screen.getByText('home').previousElementSibling).toHaveTextContent('G then H')
})

test('a held key is pressed in the list until it is let go, or the window loses the focus', () => {
  render(<KeyList keys={[['← →', 'move'], ['P', 'play'], ['⇧P', 'previous']]} />)
  fireEvent.keyDown(document.body, { key: 'ArrowLeft', code: 'ArrowLeft' })
  expect(pressed()).toEqual(['←'])
  fireEvent.keyDown(document.body, { key: 'P', code: 'KeyP', shiftKey: true })
  expect(pressed()).toEqual(['←', '⇧P'])
  // Shift is let go first, so the key up has another character.
  fireEvent.keyUp(document.body, { key: 'p', code: 'KeyP' })
  expect(pressed()).toEqual(['←'])
  fireEvent.blur(window)
  expect(pressed()).toEqual([])
  fireEvent.keyDown(document.body, { key: 'p', code: 'KeyP', metaKey: true })
  expect(pressed()).toEqual([])
})

test('a key has the name the lists use', () => {
  const names = (key: string, shiftKey = false) => keyNames({ key, shiftKey })
  expect(names(' ')).toEqual(['Space'])
  expect(names('Escape')).toEqual(['Esc'])
  expect(names('g')).toEqual(['G'])
  expect(names('?', true)).toEqual(['?'])
  expect(names('Tab', true)).toEqual(['⇧Tab'])
  expect(names('4')).toEqual(['4', '1–9'])
})
