import { everyFrame } from '@kow/shared'
import type { GlassSource } from '../player/glass/sources'

/* A made-up film still for the preview of the player's glass: a bright sky and snow, a dark wood and a town with many small lights
   and colours. It is wider than the player, and a shot moves along it and back. */

const WIDE = 1.5 // pictures side by side
/** The same numbers each time, so that the still is always the same. */
const random = (seed: number) => () => ((seed = (seed * 16807) % 2147483647) / 2147483647)

/** Draws the still at `along` (0 to 1) in the colours of the theme on `el`. */
function paint(ctx: CanvasRenderingContext2D, el: HTMLElement, along: number) {
  const { width: w, height: h } = ctx.canvas
  const css = getComputedStyle(el)
  const colour = (name: string) => css.getPropertyValue(name).trim()
  const [ground, text] = [colour('--ground'), colour('--text')]
  const charts = [2, 3, 4, 5, 6].map((n) => colour(`--chart-${n}`))
  const [, sky, , wood] = charts
  const fill = (c: string, a: number, draw: () => void) => { ctx.globalAlpha = a; ctx.fillStyle = c; ctx.beginPath(); draw(); ctx.fill() }
  const all = () => ctx.rect(0, 0, w * (1 + WIDE), h)
  ctx.setTransform(1, 0, 0, 1, -along * WIDE * w, 0)
  fill(sky!, 1, all)
  fill(text, 0.45, all)
  fill(text, 0.95, () => ctx.arc(w * 0.36, h * 0.28, h * 0.15, 0, 7))
  const hills = (seed: number, base: number, high: number) => () => {
    const r = random(seed)
    ctx.moveTo(0, h)
    for (let x = 0; x <= 16; x++) ctx.lineTo((x / 16) * w * (1 + WIDE), h * (base - high * r()))
    ctx.lineTo(w * (1 + WIDE), h)
  }
  fill(sky!, 0.8, hills(11, 0.62, 0.42))
  fill(text, 0.92, hills(29, 0.72, 0.3))
  const r = random(5)
  // The wood, from under the play button to the right.
  for (let i = 0; i < 46; i++) {
    const x = w * (0.5 + r() * 0.75), y = h * (0.86 + r() * 0.2), tall = h * (0.25 + r() * 0.5)
    fill(i % 3 ? ground : wood!, i % 3 ? 0.86 : 0.7, () => { ctx.moveTo(x, y - tall); ctx.lineTo(x + tall * 0.24, y); ctx.lineTo(x - tall * 0.24, y) })
  }
  // The town.
  fill(ground, 0.9, () => ctx.rect(w * 1.45, 0, w * 1.1, h))
  for (let i = 0; i < 420; i++) {
    const x = w * (1.46 + r() * 1.06), y = h * r(), s = h * (0.012 + r() * r() * 0.09)
    fill(i % 7 ? charts[i % 5]! : text, 0.55 + 0.45 * r(), () => { if (i % 2) ctx.arc(x, y, s / 2, 0, 7); else ctx.rect(x, y, s, s * 1.4) })
  }
  ctx.globalAlpha = 1
}

/** The still on `canvas`, as a source for the glass. It moves while the preview plays (`--pf-along`, PlayerGlassSettings.css). */
export function drawnScene(canvas: HTMLCanvasElement): GlassSource & { stop: () => void } {
  // Read back only to shade the plain buttons; small enough to draw on the CPU.
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  const watchers = new Set<() => void>()
  let running: (() => void) | undefined
  let drawn = false // an empty canvas is no picture: the glass would take it for a film that it may not read
  const draw = () => {
    if (!ctx) return
    paint(ctx, canvas, Number(getComputedStyle(canvas).getPropertyValue('--pf-along')) || 0)
    drawn = true
    watchers.forEach((fresh) => fresh())
  }
  const rest = () => { running?.(); running = undefined; draw() }
  const play = () => { running ??= everyFrame(() => { draw(); return true }) }
  const size = new ResizeObserver(() => {
    canvas.width = Math.max(1, canvas.clientWidth)
    canvas.height = Math.max(1, canvas.clientHeight)
    draw()
  })
  const off = new AbortController()
  canvas.addEventListener('animationstart', play, { signal: off.signal })
  for (const type of ['animationend', 'animationcancel']) canvas.addEventListener(type, rest, { signal: off.signal })
  size.observe(canvas)
  return {
    element: canvas,
    picture: () => (drawn && canvas.width > 1 ? { image: canvas, w: canvas.width, h: canvas.height } : undefined),
    watch(fresh) { watchers.add(fresh); return () => watchers.delete(fresh) },
    stop() { running?.(); size.disconnect(); off.abort(); watchers.clear() },
  }
}
