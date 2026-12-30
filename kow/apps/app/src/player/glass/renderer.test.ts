import { afterEach, expect, test, vi } from 'vitest'
import { GlassRenderer, PictureEmpty } from './renderer'

const IPHONE = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.3 Mobile/15E148 Safari/604.1'
const CHROME = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36'

afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks() })

/** A renderer whose WebGL only notes what it is asked. */
function rig(userAgent: string, alphas: number[] = []) {
  vi.stubGlobal('navigator', { userAgent })
  const calls: Record<string, unknown[][]> = {}
  const gl = new Proxy({} as Record<string, unknown>, {
    get: (_, name: string) => /^[A-Z_0-9]+$/.test(name) ? name : (...args: unknown[]) => {
      (calls[name] ??= []).push(args)
      if (name === 'isContextLost') return false
      if (name === 'readPixels') (args[6] as Uint8Array).fill(alphas.shift() ?? 255)
      return {}
    },
  })
  const small = { canvas: document.createElement('canvas'), drawImage: vi.fn() }
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(((kind: string) => (kind === '2d' ? small : gl)) as never)
  const renderer = new GlassRenderer(document.createElement('canvas'))
  calls.texImage2D = []
  return { renderer, small, uploaded: () => calls.texImage2D!.map((args) => args.at(-1)), mipmaps: () => calls.generateMipmap?.length ?? 0 }
}

test('Safari gets each frame straight from the video: a 2D canvas between them made the glass too slow', () => {
  const { renderer, small, uploaded, mipmaps } = rig(IPHONE)
  const video = document.createElement('video')
  renderer.take({ image: video, w: 1920, h: 1080 }, 8, 400)
  expect(uploaded()).toEqual([video])
  expect(mipmaps()).toBe(1)
  expect(small.drawImage).not.toHaveBeenCalled()
})

test('Safari has no frame for WebGL before the film plays: the 2D canvas is tried, and the next frame goes straight again', () => {
  const { renderer, small, uploaded } = rig(IPHONE, [0, 255])
  const picture = { image: document.createElement('video'), w: 1920, h: 1080 }
  renderer.take(picture, 8, 400)
  renderer.take(picture, 8, 400)
  expect(uploaded()).toEqual([picture.image, small.canvas, picture.image])
})

test('a frame that is empty both ways says so', () => {
  const { renderer } = rig(IPHONE, [0, 0])
  expect(() => renderer.take({ image: document.createElement('video'), w: 1920, h: 1080 }, 8, 400)).toThrow(PictureEmpty)
})

test('Chrome gets a video through the 2D canvas, which keeps the colours of HDR', () => {
  const { renderer, small, uploaded, mipmaps } = rig(CHROME)
  renderer.take({ image: document.createElement('video'), w: 1920, h: 1080 }, 8, 400)
  expect(uploaded()).toEqual([small.canvas])
  expect(mipmaps()).toBe(0)
})

test('a picture that is no video goes through the 2D canvas in Safari too', () => {
  const { renderer, small, uploaded } = rig(IPHONE)
  renderer.take({ image: document.createElement('canvas'), w: 640, h: 360 }, 8, 200)
  expect(uploaded()).toEqual([small.canvas])
})
