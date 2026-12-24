import { afterEach, expect, test, vi } from 'vitest'
import { drawnScene } from './glassScene'

afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks() })

test('the scene offers no picture before it is drawn: the glass would take the empty canvas for a film it may not read', () => {
  let sized = () => {}
  vi.stubGlobal('ResizeObserver', class { constructor(fn: () => void) { sized = fn } observe() {} disconnect() {} })
  const canvas = document.createElement('canvas')
  const ctx = new Proxy({ canvas }, { get: (t, k) => (k in t ? t[k as 'canvas'] : () => {}), set: () => true })
  vi.spyOn(canvas, 'getContext').mockReturnValue(ctx as never)
  vi.spyOn(canvas, 'clientWidth', 'get').mockReturnValue(640)
  vi.spyOn(canvas, 'clientHeight', 'get').mockReturnValue(360)
  const scene = drawnScene(canvas)
  const fresh = vi.fn()
  scene.watch(fresh)
  expect(scene.picture()).toBeUndefined()
  sized()
  expect(scene.picture()).toEqual({ image: canvas, w: 640, h: 360 })
  expect(fresh).toHaveBeenCalledOnce()
  scene.stop()
})
