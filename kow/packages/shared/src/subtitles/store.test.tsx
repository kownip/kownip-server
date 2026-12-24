import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { hasCustomLook, normalizeLayers, useSubtitleStyle, type SubtitleStyleStore } from './store'
import { STORAGE_KEYS } from '../storageKeys'
import { SUBTITLE_PRESETS } from './presets'
import { DEFAULT_SUBTITLE_STYLE as D } from './style'

afterEach(() => { cleanup(); localStorage.clear(); vi.restoreAllMocks() })

test('normalizeLayers tolerates garbage', () => {
  expect(normalizeLayers('x').account).toEqual({})
  expect(normalizeLayers({ account: { size: 'big' }, device: 3 }).device).toEqual({})
})

test('hook saves changes and reads them back', async () => {
  const { result } = renderHook(() => useSubtitleStyle())
  expect(result.current.style).toEqual(D)
  act(() => result.current.setAccount({ size: 8 }))
  act(() => result.current.setDevice({ color: '#ffff00' }))
  expect(result.current.style).toMatchObject({ size: 8, color: '#ffff00' })
  await waitFor(() => expect(JSON.parse(localStorage.getItem(STORAGE_KEYS.subtitleStyle)!).device).toEqual({ color: '#ffff00' }))
  act(() => result.current.setDevice(null))
  expect(result.current.style.color).toBe(D.color)
  const again = renderHook(() => useSubtitleStyle())
  expect(again.result.current.style.size).toBe(8)
})

test.each(SUBTITLE_PRESETS.map((p) => [p.id, p.style] as const))('the preset %s is drawn as it is designed', (id, style) => {
  const { result } = renderHook(() => useSubtitleStyle())
  act(() => result.current.setPreset(id))
  expect(result.current.style).toEqual(style)
})

test('a new preset or a reset keeps the file-styling choice but drops the look', () => {
  const { result } = renderHook(() => useSubtitleStyle())
  act(() => result.current.setAccount({ size: 8, overrideEmbedded: false }))
  expect(hasCustomLook(result.current.layers.account)).toBe(true)
  act(() => result.current.setPreset('default'))
  expect(result.current.layers.account).toEqual({ overrideEmbedded: false })
  expect(hasCustomLook(result.current.layers.account)).toBe(false)
  act(() => result.current.setAccount({ size: 9 }))
  act(() => result.current.reset())
  expect(result.current.layers.account).toEqual({ overrideEmbedded: false })
  expect(result.current.style.overrideEmbedded).toBe(false)
})

test('hook works with an async store', async () => {
  const store: SubtitleStyleStore = {
    get: async () => ({ version: 1, preset: 'default', account: { size: 10 }, device: null }),
    put: async () => { throw new Error('offline') },
  }
  const { result } = renderHook(() => useSubtitleStyle(store))
  expect(result.current.ready).toBe(false)
  await waitFor(() => expect(result.current.ready).toBe(true))
  expect(result.current.style.size).toBe(10)
  act(() => result.current.setAccount({ size: 4 }))
  expect(result.current.style.size).toBe(4)
})
