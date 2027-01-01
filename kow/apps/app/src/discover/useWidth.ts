import { useLayoutEffect, useState } from 'react'

/** The width of an element, now and after each change; `first` until it is known. */
export function useWidth(first: number): [(el: HTMLElement | null) => void, number] {
  const [el, box] = useState<HTMLElement | null>(null)
  const [width, setWidth] = useState(first)
  useLayoutEffect(() => {
    if (!el) return
    const measure = () => { if (el.clientWidth > 0) setWidth(el.clientWidth) }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [el])
  return [box, width]
}
