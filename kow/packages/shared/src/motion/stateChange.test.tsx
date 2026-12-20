import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { WatchedIcon } from '../icons/WatchedIcon'
import { useStateChange } from './stateChange'

const moved = vi.fn<(el: Element) => void>()
function Watched({ on }: { on?: boolean }) {
  const button = useStateChange<HTMLButtonElement>(on)
  return <button ref={button}><WatchedIcon on={!!on} /><span data-state-text>{on ? 'Watched' : 'Not watched'}</span></button>
}

afterEach(() => { cleanup(); moved.mockReset(); Reflect.deleteProperty(Element.prototype, 'animate') })

test('the icon and the words move when the state changes, and not when it first shows', () => {
  Object.defineProperty(Element.prototype, 'animate', { configurable: true, value(this: Element) { moved(this); return { cancel: () => {}, currentTime: 0 } } })
  const { rerender, container } = render(<Watched />)
  rerender(<Watched on={false} />)
  expect(moved).not.toHaveBeenCalled()
  rerender(<Watched on />)
  expect(moved.mock.calls.map(([el]) => el)).toEqual([container.querySelector('svg'), container.querySelector('span')])
  expect(container.querySelector('svg')).toHaveAttribute('data-watched', 'true')
})
