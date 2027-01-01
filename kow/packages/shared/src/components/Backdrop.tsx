import { useEffect, useRef } from 'react'
import './Backdrop.css'
import { tokenMs } from '../motion/time'
import { paintBackdrop } from './backdropCanvas'

/** Three fixed colour fields behind everything, in the person's palette or in the colours of a page (useGlow). Decorative only. */
export function Backdrop() {
  const canvases = useRef<(HTMLCanvasElement | null)[]>([])

  useEffect(() => {
    const all = canvases.current.filter((c): c is HTMLCanvasElement => !!c)
    const [base] = all
    if (!base || all.length < 3) return
    const doc = document.documentElement
    // Three bitmaps, stacked bottom to top. A new look is painted onto a free one, which fades in over the rest;
    // when it is fully in, the ones under it are dropped. A change that arrives mid-fade freezes the fade where
    // it is and fades the next one in over that, so sweeping across several schemes never jumps.
    type Layer = { el: HTMLCanvasElement; run?: Animation }
    let stack: Layer[] = [{ el: base }]
    for (const el of all) {
      el.style.opacity = el === base ? '1' : '0'
      el.style.zIndex = '1'
    }
    paintBackdrop(base, doc)

    const top = () => stack[stack.length - 1]!
    /** The top layer is the whole picture: hide what is under it. */
    const flatten = () => {
      const keep = top()
      for (const layer of stack) {
        layer.run?.cancel()
        layer.run = undefined
        layer.el.style.opacity = layer === keep ? '1' : '0'
        layer.el.style.zIndex = '1'
      }
      stack = [keep]
    }
    const fade = () => {
      if (typeof base.animate !== 'function') {
        flatten()
        return paintBackdrop(top().el, doc)
      }
      let free = all.find((el) => !stack.some((layer) => layer.el === el))
      if (!free) {
        flatten()
        free = all.find((el) => el !== top().el)
      }
      if (!free) return
      const under = top()
      if (under.run) {
        // Freeze the fade that was running at the opacity it had reached.
        const reached = getComputedStyle(under.el).opacity
        under.run.cancel()
        under.run = undefined
        under.el.style.opacity = reached
      }
      const duration = tokenMs('--dur-wash')
      const easing = getComputedStyle(doc).getPropertyValue('--ease-soft').trim() || undefined
      paintBackdrop(free, doc)
      free.style.opacity = '1'
      free.style.zIndex = String(stack.length + 1)
      const layer: Layer = { el: free }
      stack.push(layer)
      layer.run = free.animate([{ opacity: 0 }, { opacity: 1 }], { duration, easing })
      layer.run.onfinish = () => {
        if (top() === layer) flatten()
      }
    }

    // Scheme changes can arrive in bursts (a drag over the options, a theme and a scheme together); one fade
    // per burst, painted from the tokens as they are when it starts.
    let queued: number | undefined
    const changed = () => {
      if (queued !== undefined) return
      queued = window.setTimeout(() => {
        queued = undefined
        fade()
      }, 90)
    }
    let timer: number | undefined
    const resized = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => {
        flatten()
        paintBackdrop(top().el, doc)
      }, 150)
    }
    window.addEventListener('resize', resized)
    const watch = new MutationObserver(changed)
    watch.observe(doc, { attributes: true, attributeFilter: ['data-theme', 'data-scheme', 'data-glow'] })
    return () => {
      window.clearTimeout(timer)
      window.clearTimeout(queued)
      window.removeEventListener('resize', resized)
      watch.disconnect()
      for (const layer of stack) layer.run?.cancel()
    }
  }, [])

  return (
    <div className="backdrop" aria-hidden="true">
      <canvas ref={(el) => { canvases.current[0] = el }} className="backdrop-canvas" />
      <canvas ref={(el) => { canvases.current[1] = el }} className="backdrop-canvas" />
      <canvas ref={(el) => { canvases.current[2] = el }} className="backdrop-canvas" />
    </div>
  )
}
