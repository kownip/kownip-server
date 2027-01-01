// Reads colours from a picture: the browser draws it on a very small canvas, and `read` gets the pixels.
import { useEffect, useState } from 'react'

/** What `read` makes of the picture's pixels, drawn at `size`. `done` once the picture has loaded or failed (a tainted
    canvas or a load error ends with no value). `size` and `read` must be constants of the caller's module. */
export function usePictureReading<T>(url: string | undefined, size: { w: number; h: number }, read: (data: Uint8ClampedArray) => T | undefined): { value?: T; done: boolean } {
  const [reading, setReading] = useState<{ url: string; value?: T }>()
  useEffect(() => {
    if (!url) return
    let live = true
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => {
      if (!live) return
      let value: T | undefined
      try {
        const canvas = document.createElement('canvas')
        canvas.width = size.w; canvas.height = size.h
        const ctx = canvas.getContext('2d', { willReadFrequently: true })
        if (ctx) {
          ctx.drawImage(img, 0, 0, size.w, size.h)
          value = read(ctx.getImageData(0, 0, size.w, size.h).data)
        }
      } catch { /* a tainted canvas: no value */ }
      setReading({ url, value })
    }
    img.onerror = () => { if (live) setReading({ url }) }
    img.src = url
    return () => { live = false; img.onload = null; img.onerror = null }
  }, [url, size, read])
  return reading && reading.url === url ? { value: reading.value, done: true } : { done: false }
}
