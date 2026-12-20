import { afterEach, expect, test } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { Spotlight } from './Spotlight'

afterEach(cleanup)

/** A spotlight on an element whose place the test moves. */
function lit() {
  const el = document.createElement('button')
  document.body.append(el)
  let top = 100
  el.getBoundingClientRect = () => new DOMRect(0, top, 100, 40)
  const target = () => el
  render(<Spotlight target={target} label="Tip" title="Tip" onClose={() => {}}>Words</Spotlight>)
  return { el, move: (to: number) => { top = to }, y: () => screen.getByRole('dialog').style.getPropertyValue('--y') }
}

test.each(['transitionend', 'animationend', 'scroll'])('it follows its target after %s, with no wait for a fixed time', (type) => {
  const { el, move, y } = lit()
  expect(y()).toBe('120px')
  move(300)
  act(() => { el.dispatchEvent(new Event(type, { bubbles: true })) })
  expect(y()).toBe('320px')
})
