import { createRef } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { AudioIcon, QualityIcon, SubtitlesIcon } from '@kow/shared'
import { PlaybackMenu, type PlaybackCategory, type PlaybackMenuHandle } from './PlaybackMenu'

afterEach(cleanup)

function makeCategories(subCount = 3, onPick = vi.fn()): PlaybackCategory[] {
  const subs = Array.from({ length: subCount }, (_, i) => ({
    key: `sub-${i}`,
    label: i === 0 ? 'Off' : `Track ${i}`,
    checked: i === 0,
    onSelect: () => onPick(`sub-${i}`),
  }))
  return [
    {
      id: 'quality',
      label: 'Video Quality',
      icon: <QualityIcon />,
      options: [
        { key: '1080p', label: '1080p', checked: true, onSelect: () => onPick('1080p') },
        { key: '720p', label: '720p', checked: false, onSelect: () => onPick('720p') },
      ],
      footer: 'Direct Play',
    },
    {
      id: 'audio',
      label: 'Audio',
      icon: <AudioIcon />,
      options: [
        { key: 'ja', label: 'Japanese', badge: 'AAC 2.0', checked: true, onSelect: () => onPick('ja') },
        { key: 'en', label: 'English', badge: 'Opus 2.0', checked: false, onSelect: () => onPick('en') },
      ],
      footer: 'Transcoding audio',
    },
    {
      id: 'subtitles',
      label: 'Subtitles',
      icon: <SubtitlesIcon />,
      options: subs,
    },
  ]
}

describe('PlaybackMenu', () => {
  it('spans the window on a phone held upright, and keeps its own width and place otherwise', () => {
    const real = window.matchMedia
    for (const phone of [true, false]) {
      window.matchMedia = ((query: string) => ({ matches: phone, media: query })) as unknown as typeof window.matchMedia
      render(<PlaybackMenu categories={makeCategories(3)} />)
      fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
      const panel = screen.getByRole('dialog', { name: 'Playback Settings' })
      expect(panel.hasAttribute('data-span')).toBe(phone)
      expect(panel.style.left === '').toBe(phone)
      cleanup()
    }
    window.matchMedia = real
  })

  it('switches categories on the left rail, picks an option, and closes', () => {
    const onPick = vi.fn()
    const onOpenChange = vi.fn()
    render(<PlaybackMenu categories={makeCategories(3, onPick)} onOpenChange={onOpenChange} />)

    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(onOpenChange).toHaveBeenLastCalledWith(true)
    expect(screen.getByText('Direct Play')).toBeInTheDocument()
    expect(screen.queryByRole('searchbox')).toBeNull()

    fireEvent.click(screen.getByRole('tab', { name: 'Audio' }))
    expect(screen.getByText('Transcoding audio')).toBeInTheDocument()
    const enRow = screen.getByRole('menuitemradio', { name: /English/ })
    expect(enRow.querySelector('.pm-opt-badge')).toHaveTextContent('Opus 2.0')
    fireEvent.click(enRow)
    expect(onPick).toHaveBeenCalledWith('en')
    expect(screen.queryByRole('dialog', { name: 'Playback Settings' })).toBeNull()
    expect(onOpenChange).toHaveBeenLastCalledWith(false)
  })

  it('shows a search bar only when options exceed 6, filters live, and clears on tab switch', () => {
    render(<PlaybackMenu categories={makeCategories(9)} />)
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    expect(screen.queryByRole('searchbox')).toBeNull()

    fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
    const search = screen.getByRole('searchbox', { name: 'Filter Subtitles' })
    expect(screen.getByText('9 of 9')).toBeInTheDocument()

    fireEvent.change(search, { target: { value: 'Track 7' } })
    expect(screen.getByText('1 of 9')).toBeInTheDocument()
    expect(screen.getByRole('menuitemradio', { name: 'Track 7' })).toBeInTheDocument()
    expect(screen.queryByRole('menuitemradio', { name: 'Off' })).toBeNull()

    fireEvent.change(search, { target: { value: 'zzz' } })
    expect(screen.getByText('No matches for "zzz"')).toBeInTheDocument()

    fireEvent.click(screen.getByRole('tab', { name: 'Video Quality' }))
    fireEvent.click(screen.getByRole('tab', { name: 'Subtitles' }))
    expect(screen.getByRole('searchbox', { name: 'Filter Subtitles' })).toHaveValue('')
    expect(screen.getByText('9 of 9')).toBeInTheDocument()
  })

  it('supports imperative openTab, Arrow keys on the rail, and Escape to close', () => {
    const ref = createRef<PlaybackMenuHandle>()
    render(<PlaybackMenu ref={ref} categories={makeCategories(3)} />)

    act(() => { ref.current?.openTab('audio') })
    const audioTab = screen.getByRole('tab', { name: 'Audio' })
    expect(audioTab).toHaveAttribute('aria-selected', 'true')

    fireEvent.keyDown(audioTab, { key: 'ArrowDown' })
    expect(screen.getByRole('tab', { name: 'Subtitles' })).toHaveAttribute('aria-selected', 'true')

    fireEvent.keyDown(screen.getByRole('dialog', { name: 'Playback Settings' }), { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Playback Settings' })).toBeNull()
  })

  it('a switch changes its setting and keeps the menu open', () => {
    const onChange = vi.fn()
    render(<PlaybackMenu categories={[...makeCategories(), { id: 'other', label: 'Other Settings', icon: <QualityIcon />, switches: [{ key: 'debug', label: 'Debug Info', checked: false, onChange }] }]} />)
    fireEvent.click(screen.getByRole('button', { name: 'Playback Settings' }))
    fireEvent.click(screen.getByRole('tab', { name: 'Other Settings' }))
    expect(screen.queryByText(/No matches/)).toBeNull()
    fireEvent.click(screen.getByRole('switch', { name: 'Debug Info' }))
    expect(onChange).toHaveBeenCalledWith(true)
    expect(screen.getByRole('dialog', { name: 'Playback Settings' })).toBeInTheDocument()
  })
})
