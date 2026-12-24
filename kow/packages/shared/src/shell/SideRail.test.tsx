/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { Link, MemoryRouter, useLocation } from 'react-router'
import { Shell } from './Shell'

beforeEach(() => { vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(100) }) // jsdom has no layout
afterEach(() => { cleanup(); localStorage.clear(); vi.restoreAllMocks() })

/** A destination's own list whose links live in the query, as the Download page's tabs do. */
function Tabs() {
  const { search } = useLocation()
  const on = (tab: string) => (new URLSearchParams(search).get('tab') === tab ? 'page' : undefined)
  return (
    <ul>
      <li><Link to="/download?tab=history" aria-current={on('history')}>History</Link></li>
      <li><Link to="/download?tab=blocklist" aria-current={on('blocklist')}>Blocklist</Link></li>
    </ul>
  )
}

function renderAt(path: string) {
  render(
    <MemoryRouter initialEntries={[path]}>
      <Shell
        groups={[[
          { to: '/download', label: 'Download', icon: null, sub: <Tabs />, leaveSub: true },
          { to: '/library', label: 'Library', icon: null },
        ]]}
        brandHref="#/"
        brandLabel="Home"
        account={null}
      />
    </MemoryRouter>,
  )
  return screen.getByRole('navigation', { name: 'Main' })
}

// Read from disk because vitest blanks imported CSS.
const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Shell.css'), 'utf8')
/** The links that show their glass: what the rule in Shell.css selects. */
const lit = (rail: HTMLElement) => {
  const selector = /^(\.side-rail-list a\[aria-current="page"\]:not\(:where\(.+) \{$/m.exec(css)![1]!
  return Array.from(rail.ownerDocument.querySelectorAll(selector), (link) => link.textContent)
}

test('a click on a destination moves the glass to it', async () => {
  const rail = renderAt('/library')
  expect(lit(rail)).toEqual([expect.stringContaining('Library')])
  fireEvent.click(screen.getByRole('link', { name: 'Download' }))
  await waitFor(() => expect(lit(rail)).toEqual([expect.stringContaining('Download')]))
  expect(screen.getByRole('link', { name: 'Library' })).not.toHaveAttribute('aria-current')
})

test('a page in the list of a destination takes the glass from it, also when only the query changes', async () => {
  const rail = renderAt('/download')
  fireEvent.click(screen.getByRole('link', { name: 'History' }))
  await waitFor(() => expect(lit(rail)).toEqual(['History']))
  fireEvent.click(screen.getByRole('link', { name: 'Blocklist' }))
  await waitFor(() => expect(lit(rail)).toEqual(['Blocklist']))
  // The destination keeps its colour.
  expect(screen.getByRole('link', { name: 'Download' })).toHaveAttribute('aria-current', 'page')
})

test('the glass goes back to the destination when its list folds, and when the side rail is narrow', async () => {
  const rail = renderAt('/download?tab=history')
  await waitFor(() => expect(lit(rail)).toEqual(['History']))
  // Pressing the destination while on it folds its list.
  fireEvent.click(screen.getByRole('link', { name: 'Download' }))
  await waitFor(() => expect(rail.querySelector('.side-rail-sub')).toHaveAttribute('data-folded'))
  expect(lit(rail)).toContainEqual(expect.stringContaining('Download'))
  fireEvent.click(screen.getByRole('link', { name: 'Download' }))
  await waitFor(() => expect(lit(rail)).toEqual(['History']))
  fireEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }))
  expect(lit(rail)).toContainEqual(expect.stringContaining('Download'))
})

test('a drag of a link is not the drag of the browser', () => {
  renderAt('/download')
  expect(fireEvent.dragStart(screen.getByRole('link', { name: 'Library' }))).toBe(false)
})

test('a list folded by hand unfolds again when you come back to its page', async () => {
  const rail = renderAt('/download')
  const sub = () => rail.querySelector('.side-rail-sub') as HTMLElement
  await waitFor(() => expect(sub()).not.toHaveAttribute('data-folded'))
  // Fold it by pressing the destination you are on.
  fireEvent.click(screen.getByRole('link', { name: 'Download' }))
  await waitFor(() => expect(sub()).toHaveAttribute('data-folded'))
  // Leave, then come back to the same path: the first press unfolds it.
  fireEvent.click(screen.getByRole('link', { name: 'Library' }))
  await waitFor(() => expect(screen.getByRole('link', { name: 'Library' })).toHaveAttribute('aria-current', 'page'))
  fireEvent.click(screen.getByRole('link', { name: 'Download' }))
  await waitFor(() => expect(screen.getByRole('link', { name: 'Download' })).toHaveAttribute('aria-current', 'page'))
  await waitFor(() => expect(sub()).not.toHaveAttribute('data-folded'))
})

test('in a low window a new page brings its link into view', async () => {
  const seen: (string | null)[] = []
  HTMLElement.prototype.scrollIntoView = function (this: HTMLElement) { seen.push(this.textContent) }
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(900)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(300)
  try {
    renderAt('/download')
    fireEvent.click(screen.getByRole('link', { name: 'Blocklist' }))
    await waitFor(() => expect(seen.at(-1)).toBe('Blocklist'))
  } finally { delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView }
})

describe('the tip of the collapsed side rail', () => {
  const box = (top: number, height: number, right: number) => ({ top, bottom: top + height, height, right, left: 24, width: right - 24, x: 24, y: top, toJSON: () => '' })
  const tip = (rail: HTMLElement) => rail.querySelector<HTMLElement>('.side-rail-tip[data-on]')
  const collapsed = () => { localStorage.setItem('kow.rail', 'closed'); return renderAt('/library') }

  test('it names the item under the pointer, beside the list that would clip it, and goes with the pointer', () => {
    const rail = collapsed()
    const link = screen.getByRole('link', { name: 'Library' })
    vi.spyOn(rail.querySelector('.side-rail-list')!, 'getBoundingClientRect').mockReturnValue(box(90, 600, 80))
    vi.spyOn(link, 'getBoundingClientRect').mockReturnValue(box(200, 44, 67))
    fireEvent.pointerOver(link)
    expect(tip(rail)).toHaveTextContent('Library')
    expect(tip(rail)).toHaveStyle({ left: '75px', top: '222px' })
    expect(tip(rail)!.closest('.side-rail-list')).toBeNull()
    expect(css).toMatch(/^\.side-rail-tip \{ position: fixed;/m)
    fireEvent.pointerOver(screen.getByRole('button', { name: 'Collapse sidebar' }))
    expect(tip(rail)).toHaveTextContent('Expand sidebar')
    fireEvent.pointerLeave(rail)
    expect(tip(rail)).toBeNull()
  })

  test('it follows the focused item while the list scrolls, and hides while the item is out of the list', () => {
    const rail = collapsed()
    const link = screen.getByRole('link', { name: 'Library' })
    const list = rail.querySelector('.side-rail-list')!
    vi.spyOn(list, 'getBoundingClientRect').mockReturnValue(box(90, 300, 80))
    const place = vi.spyOn(link, 'getBoundingClientRect').mockReturnValue(box(300, 44, 67))
    fireEvent.focusIn(link)
    expect(tip(rail)).toHaveAttribute('data-by', 'focus') // Shell.css shows it for the keyboard only
    place.mockReturnValue(box(200, 44, 67))
    fireEvent.scroll(list)
    expect(tip(rail)).toHaveStyle({ top: '222px' })
    place.mockReturnValue(box(20, 44, 67))
    fireEvent.scroll(list)
    expect(tip(rail)).toBeNull()
  })

  test('on a wide window, which zooms the side rail, the tip is beside its item', () => {
    const rail = collapsed()
    Object.defineProperty(rail, 'currentCSSZoom', { value: 1.5 })
    const link = screen.getByRole('link', { name: 'Library' })
    vi.spyOn(rail.querySelector('.side-rail-list')!, 'getBoundingClientRect').mockReturnValue(box(90, 600, 120))
    vi.spyOn(link, 'getBoundingClientRect').mockReturnValue(box(300, 66, 99))
    fireEvent.pointerOver(link)
    expect(tip(rail)).toHaveStyle({ left: '74px', top: '222px' })
  })

  test('the open side rail has no tip: it shows the names', () => {
    const rail = renderAt('/library')
    fireEvent.pointerOver(screen.getByRole('link', { name: 'Library' }))
    expect(rail.querySelector('.side-rail-tip')).toBeNull()
  })
})
