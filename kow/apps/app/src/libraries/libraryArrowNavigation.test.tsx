import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { Select } from '@kow/shared'
import { libraryArrowNavigation } from './libraryArrowNavigation'

afterEach(() => { cleanup(); vi.restoreAllMocks() })

test('toolbar arrows stay on the row and down moves to a title without opening a menu', () => {
  vi.spyOn(HTMLElement.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList)
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    const label = this.getAttribute('aria-label') ?? ''
    const [x, y] = label.startsWith('Genre') ? [0, 0] : label.startsWith('Find') ? [200, 0] : label.startsWith('Sort') ? [400, 0] : [20, 100]
    return { left: x, right: x + 100, top: y, bottom: y + 30, width: 100, height: 30 } as DOMRect
  })
  const items = [{ label: 'One', onSelect: vi.fn() }, { label: 'Two', onSelect: vi.fn() }]
  render(<div role="presentation" onKeyDown={libraryArrowNavigation}>
    <div className="lp-tools"><Select name="Genre" value="One" items={items} navigateOnArrows />
      <input type="search" aria-label="Find in Anime" />
      <Select name="Sort By" value="One" items={items} navigateOnArrows /></div>
    <a href="#title" aria-label="Title">Title</a>
  </div>)
  const genre = screen.getByRole('button', { name: 'Genre: One' })
  const find = screen.getByRole('searchbox', { name: 'Find in Anime' })
  const sort = screen.getByRole('button', { name: 'Sort By: One' })
  genre.focus()
  fireEvent.keyDown(genre, { key: 'ArrowRight' })
  expect(find).toHaveFocus()
  fireEvent.keyDown(find, { key: 'ArrowRight' })
  expect(sort).toHaveFocus()
  fireEvent.keyDown(sort, { key: 'ArrowDown' })
  expect(screen.getByRole('link', { name: 'Title' })).toHaveFocus()
  expect(screen.queryByRole('menu')).toBeNull()
  genre.focus()
  fireEvent.keyDown(genre, { key: 'ArrowDown' })
  expect(screen.getByRole('link', { name: 'Title' })).toHaveFocus()
  expect(screen.queryByRole('menu')).toBeNull()
  fireEvent.click(genre, { detail: 0 }) // native Space/Enter activation of the button
  expect(screen.getByRole('menu', { name: 'Genre' })).toBeInTheDocument()
})
