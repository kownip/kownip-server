import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { installPress } from './pressable'

const moves: { el: Element; to: unknown }[] = []
let uninstall = () => {}
const plain = window.getComputedStyle.bind(window)

beforeEach(() => {
  vi.useFakeTimers()
  moves.length = 0
  // jsdom has no animations: keep what was asked for, and end the way in at once.
  Element.prototype.animate = function (this: Element, frames) {
    moves.push({ el: this, to: frames })
    return { finished: Promise.resolve(), cancel: () => {} } as unknown as Animation
  }
  vi.spyOn(window, 'getComputedStyle').mockImplementation((el) => plain(el))
  uninstall = installPress()
})
afterEach(async () => {
  uninstall()
  await settle() // the way out of a press that was still held
  vi.restoreAllMocks()
  vi.useRealTimers()
  Reflect.deleteProperty(Element.prototype, 'animate')
  document.documentElement.removeAttribute('data-reduced-motion')
  document.body.innerHTML = ''
})

const draw = (html: string) => { document.body.innerHTML = html; return document.querySelector<HTMLElement>('#hit')! }
const send = (el: EventTarget, type: string, over: PointerEventInit = {}) =>
  el.dispatchEvent(new PointerEvent(type, { bubbles: true, isPrimary: true, button: 0, pointerId: 1, pointerType: 'mouse', clientX: 50, clientY: 50, ...over }))
const isPressed = (el: Element) => el.hasAttribute('data-pressed')
const settle = () => vi.advanceTimersByTimeAsync(0)
const touch = { pointerType: 'touch' }

test('the mouse presses a button in on the way down, holds it, and lets it go on the way up', async () => {
  const button = draw('<button id="hit">Play</button>')
  send(button, 'pointerdown')
  expect(isPressed(button)).toBe(true)
  await vi.advanceTimersByTimeAsync(2000)
  expect(isPressed(button)).toBe(true)
  expect(moves).toHaveLength(1)
  send(window, 'pointerup')
  await settle()
  expect(isPressed(button)).toBe(false)
  expect(moves.map((m) => m.el)).toEqual([button, button])
})

test.each([
  ['a link', '<a id="hit" href="#/title/1" style="display: block">Dune</a>'],
  ['a tab', '<div id="hit" role="tab">Cast</div>'],
  ['a marked row', '<div id="hit" data-press>Row</div>'],
])('%s is pressed, also from a part inside it', async (_, html) => {
  const hit = draw(html)
  hit.insertAdjacentHTML('beforeend', '<i></i>')
  send(hit.querySelector('i')!, 'pointerdown')
  expect(isPressed(hit)).toBe(true)
})

test.each([
  ['a disabled button', '<div data-press><button id="hit" disabled>Play</button></div>'],
  ['a control that says it is disabled', '<button id="hit" aria-disabled="true">Play</button>'],
  ['a text field in a row', '<div data-press><input id="hit"></div>'],
  ['a backdrop', '<div data-press="none" id="hit"></div>'],
  ['plain text', '<p id="hit">Words</p>'],
])('%s is not pressed, and neither is what is around it', (_, html) => {
  send(draw(html), 'pointerdown')
  expect(moves).toEqual([])
})

test('the press moves the part, or the parent, that the markup names', () => {
  send(draw('<button id="hit"><span data-press-part></span></button>'), 'pointerdown')
  send(draw('<li><button id="hit" data-press="parent"></button></li>'), 'pointerdown')
  expect(moves.map((m) => m.el.tagName)).toEqual(['SPAN', 'LI'])
})

test('a title that is an inline link presses its heading; a link in a sentence only dims', () => {
  send(draw('<h3><a id="hit" href="#/a">Dune</a></h3>'), 'pointerdown')
  expect(moves[0]!.el.tagName).toBe('H3')
  send(window, 'pointerup')
  send(draw('<p>See <a id="hit" href="#/a">Dune</a> first.</p>'), 'pointerdown')
  expect(moves.at(-1)).toMatchObject({ el: { tagName: 'A' }, to: [{}, { opacity: 0.6 }] })
})

test('a quick tap shows a press; a swipe and a scroll do not', async () => {
  const card = draw('<button id="hit">Card</button>')
  send(card, 'pointerdown', touch)
  expect(isPressed(card)).toBe(false)
  send(window, 'pointermove', { ...touch, clientX: 62 })
  await vi.advanceTimersByTimeAsync(500)
  send(window, 'pointerup', touch)
  send(card, 'pointerdown', touch)
  send(window, 'pointercancel', touch)
  await vi.advanceTimersByTimeAsync(500)
  expect(moves).toEqual([])
  send(card, 'pointerdown', touch)
  send(window, 'pointerup', touch)
  expect(isPressed(card)).toBe(true)
  await settle()
  expect(isPressed(card)).toBe(false)
  expect(moves).toHaveLength(2)
})

test('a component that stops the event, the right button and reduced motion', () => {
  const button = draw('<button id="hit">Play</button>')
  button.addEventListener('pointerdown', (event) => event.stopPropagation())
  send(button, 'pointerdown', { button: 2 })
  document.documentElement.setAttribute('data-reduced-motion', '')
  send(button, 'pointerdown')
  expect(moves).toEqual([])
  document.documentElement.removeAttribute('data-reduced-motion')
  send(button, 'pointerdown')
  expect(moves).toHaveLength(1)
})
