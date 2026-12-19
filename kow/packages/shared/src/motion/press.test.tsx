import { useRef } from 'react'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { usePressSpring } from './press'

const animate = vi.fn(() => ({ currentTime: 0 }))
afterEach(() => { cleanup(); animate.mockClear(); vi.restoreAllMocks(); document.documentElement.removeAttribute('style') })

function Bar() {
  const nav = useRef<HTMLElement>(null)
  usePressSpring(nav, (el) => el.dataset.to, 'a[data-to]')
  return <nav ref={nav}><a href="#/" data-to="/">Home</a><a href="#/library" data-to="/library">Library</a></nav>
}
const setup = () => {
  Object.assign(HTMLElement.prototype, { animate })
  document.documentElement.style.setProperty('--dur-slow', '380ms')
}

test('a bar drawn again after a tap springs the tapped button back, until the spring is over', () => {
  setup()
  const now = vi.spyOn(performance, 'now').mockReturnValue(1000)
  const first = render(<Bar />)
  fireEvent.click(screen.getByText('Library'), { detail: 1 })
  first.unmount()
  now.mockReturnValue(1100)
  const second = render(<Bar />)
  expect(animate).toHaveBeenCalledOnce()
  expect(animate.mock.contexts[0]).toBe(screen.getByText('Library'))
  expect(animate.mock.results[0]!.value.currentTime).toBe(100)
  second.unmount()
  now.mockReturnValue(1200)
  const third = render(<Bar />) // a page that loads in two steps draws the bar twice
  expect(animate).toHaveBeenCalledTimes(2)
  third.unmount()
  now.mockReturnValue(1400)
  render(<Bar />)
  expect(animate).toHaveBeenCalledTimes(2)
})

test('a late arrival and a keyboard press do not spring', () => {
  setup()
  const now = vi.spyOn(performance, 'now').mockReturnValue(5000)
  const first = render(<Bar />)
  fireEvent.click(screen.getByText('Library'), { detail: 1 })
  first.unmount()
  now.mockReturnValue(5500)
  const second = render(<Bar />)
  fireEvent.click(screen.getByText('Library'), { detail: 0 })
  second.unmount()
  render(<Bar />)
  expect(animate).not.toHaveBeenCalled()
})
