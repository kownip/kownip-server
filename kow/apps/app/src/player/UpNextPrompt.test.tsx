import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { UP_NEXT_SECS, UpNextPrompt } from './UpNextPrompt'
import type { EpisodeTarget } from './upNext'

beforeEach(() => { vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'performance'] }) })
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers() })

function show(note?: string, target?: EpisodeTarget) {
  const onPlay = vi.fn()
  const onCancel = vi.fn()
  render(<UpNextPrompt next={{ id: 'e2', title: 'Two', sub: '', note }} target={target} onPlay={onPlay} onCancel={onCancel} />)
  return { onPlay, onCancel }
}
const pass = (ms: number) => act(() => { vi.advanceTimersByTime(ms) })

test('the next episode starts once when the countdown ends and advances the timer fill', () => {
  const { onPlay } = show()
  const dialog = screen.getByRole('alertdialog', { name: 'Up Next' })
  expect(dialog).toHaveTextContent('Next Episode10 s')
  const fill = dialog.querySelector('.pl-upnext-fill') as HTMLElement
  expect(fill.style.transform).toBe('scaleX(0)')
  pass((UP_NEXT_SECS - 1) * 1000)
  expect(dialog).toHaveTextContent('Next Episode1 s')
  expect(fill.style.transform).toBe('scaleX(0.9)')
  expect(onPlay).not.toHaveBeenCalled()
  pass(5000)
  expect(onPlay).toHaveBeenCalledTimes(1)
  fireEvent.click(screen.getByRole('button', { name: 'Play Now' }))
  expect(onPlay).toHaveBeenCalledTimes(1)
})

test('hovering the pill shows a preview card with episode details', () => {
  show(undefined, { id: 'e2', title: 'Two', sub: 'Show · S1 E2', place: 'S1 E2', placeLong: 'Season 1 · Episode 2', thumbUrl: '/api/v1/images/t2' })
  const btn = screen.getByRole('button', { name: 'Play Now' })
  expect(document.querySelector('.pl-ep-card')).toBeNull()
  fireEvent.pointerEnter(btn, { pointerType: 'mouse' })
  const card = document.querySelector('.pl-ep-card') as HTMLElement
  expect(card).toBeTruthy()
  expect(card).toHaveTextContent('Season 1 · Episode 2')
  expect(card).toHaveTextContent('Two')
  expect(card.querySelector('img')?.getAttribute('src')).toContain('/api/v1/images/t2')
  fireEvent.pointerLeave(btn)
  expect(document.querySelector('.pl-ep-card')).toBeNull()
})

test('a page that was hidden past the end starts it once when it comes back', () => {
  const { onPlay } = show()
  const later = performance.now() + 60_000
  vi.spyOn(performance, 'now').mockImplementation(() => later)
  pass(1000)
  expect(onPlay).toHaveBeenCalledTimes(1)
})

test('Play now answers at once and stops the countdown', () => {
  const { onPlay } = show()
  fireEvent.click(screen.getByRole('button', { name: 'Play Now' }))
  expect(onPlay).toHaveBeenCalledTimes(1)
  pass(20_000)
  expect(onPlay).toHaveBeenCalledTimes(1)
})

test('Cancel answers at once and stops the countdown', () => {
  const { onPlay, onCancel } = show()
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  pass(20_000)
  expect(onCancel).toHaveBeenCalledTimes(1)
  expect(onPlay).not.toHaveBeenCalled()
})
