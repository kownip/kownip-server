import { useState } from 'react'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { LineTabs } from './LineTabs'

afterEach(cleanup)

function Page() {
  const [value, setValue] = useState('queue')
  return <LineTabs label="Views" prefix="dl" tabs={[{ id: 'queue', label: 'Queue' }, { id: 'history', label: 'History' }]} value={value} onChange={setValue} />
}

test('a click chooses a tab: it alone is selected, and is the one Tab reaches', () => {
  render(<Page />)
  const tab = (name: string) => screen.getByRole('tab', { name })
  expect(tab('Queue')).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(tab('History'))
  expect(screen.getAllByRole('tab', { selected: true })).toEqual([tab('History')])
  expect(tab('History').tabIndex).toBe(0)
  expect(tab('Queue').tabIndex).toBe(-1)
})

test('the arrow keys move the focus and do not choose', () => {
  render(<Page />)
  screen.getByRole('tab', { name: 'Queue' }).focus()
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
  expect(screen.getByRole('tab', { name: 'History' })).toHaveFocus()
  expect(screen.getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')
})

test('the line slides from the last tab, also when the choice opens a page that draws the bar again', () => {
  const animate = vi.fn<(frames: Keyframe[]) => object>(() => ({ cancel() {}, currentTime: 0 }))
  Element.prototype.animate = animate as unknown as Element['animate']
  const left = vi.spyOn(HTMLElement.prototype, 'offsetLeft', 'get').mockImplementation(function (this: HTMLElement) { return this.textContent === 'History' ? 80 : 0 })
  const width = vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(60)
  try {
    const tabs = [{ id: 'queue', label: 'Queue' }, { id: 'history', label: 'History' }]
    const bar = (page: string, value: string) => <LineTabs key={page} label="Pages" prefix="section" tabs={tabs} value={value} onChange={() => {}} />
    const { rerender } = render(bar('a', 'queue'))
    expect(animate).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('tab', { name: 'History' }))
    rerender(bar('b', 'history'))
    expect(animate).toHaveBeenCalledOnce()
    const frames = animate.mock.calls[0]![0]
    expect(frames[0]!.transform).toBe('translateX(-80px) scaleX(1)')
    expect(frames.at(-1)!.transform).toBe('translateX(0px) scaleX(1)')
  } finally {
    left.mockRestore()
    width.mockRestore()
    delete (Element.prototype as { animate?: unknown }).animate
  }
})
