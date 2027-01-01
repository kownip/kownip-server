import { useEffect } from 'react'

/** Three CSS colours, for --backdrop-1 (top left), --backdrop-2 (right) and --backdrop-3 (bottom). */
export type Glow = readonly [string, string, string]

/** Gives the glow behind the page (Backdrop) these colours while the caller is mounted. Without them it has the person's palette. */
export function useGlow(glow: Glow | undefined) {
  useEffect(() => {
    if (!glow) return
    const root = document.documentElement
    glow.forEach((color, i) => root.style.setProperty(`--backdrop-${i + 1}`, color))
    root.dataset.glow = '' // Backdrop repaints when this attribute changes
    return () => {
      glow.forEach((_, i) => root.style.removeProperty(`--backdrop-${i + 1}`))
      delete root.dataset.glow
    }
  }, [glow])
}
