import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { startGlass } from './engine'
import { BALANCED } from './settings'
import type { GlassSource } from './sources'

const gl = vi.hoisted(() => ({ take: vi.fn(), draw: vi.fn(), forget: vi.fn(), dispose: vi.fn(), ms: [] as number[], fail: false, refuse: false, empty: 0 }))
vi.mock('./renderer', () => {
  class NoWebGL extends Error {}
  class PictureRefused extends Error {}
  class PictureEmpty extends Error {}
  class GlassRenderer {
    constructor() { if (gl.fail) throw new NoWebGL() }
    take(...a: unknown[]) { if (gl.refuse) throw new PictureRefused(); if (gl.empty-- > 0) throw new PictureEmpty(); gl.take(...a) }
    draw = gl.draw
    forget = gl.forget
    dispose = gl.dispose
    timed(work: () => void) { work(); return gl.ms }
  }
  return { GlassRenderer, NoWebGL, PictureEmpty, PictureRefused }
})

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  // jsdom has no layout: each element is 40 x 40 and the player 400 x 225.
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(400)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(225)
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) { return this.matches('.pl-btn') ? new DOMRect(10, 10, 40, 40) : new DOMRect(0, 0, 400, 225) })
  Object.assign(gl, { ms: [], fail: false, refuse: false, empty: 0 })
})
afterEach(() => { document.body.innerHTML = ''; vi.useRealTimers(); vi.unstubAllGlobals(); vi.restoreAllMocks(); vi.clearAllMocks() })

const frames = (n: number) => { for (let i = 0; i < n; i++) vi.advanceTimersToNextFrame() }

function player(shown = true) {
  document.body.innerHTML = `<div class="pl"><video></video><div class="glass"></div><div class="group"><button class="pl-btn" data-material="control" style="opacity:${shown ? 1 : 0}"></button></div></div>`
  const root = document.querySelector<HTMLElement>('.pl')!, place = document.querySelector<HTMLElement>('.glass')!, button = document.querySelector<HTMLElement>('button')!
  let fresh: (() => void) | undefined, changed = () => {}
  const counts = { total: 0, dropped: 0 }
  const source: GlassSource = {
    element: document.querySelector('video')!,
    picture: () => ({ image: document.querySelector('video')!, w: 1920, h: 1080 }),
    watch: (fn) => { fresh = fn; return () => { fresh = undefined } },
    frames: () => ({ ...counts, steady: { total: 0, dropped: 0 } }),
    follow: (fn) => { changed = fn; return () => {} },
  }
  const on = { live: vi.fn(), limit: vi.fn() }
  const glass = startGlass(place, source, { hosts: [root], fades: null }, BALANCED, on)
  const canvas = place.querySelector('canvas')!
  const show = (opacity: string) => { button.style.opacity = opacity; root.dispatchEvent(Object.assign(new Event('transitionrun'), { propertyName: 'opacity' })) }
  return { counts, root, place, source, canvas, glass, on, show, film: () => { fresh?.(); frames(1) }, watched: () => !!fresh, newVideo: () => changed() }
}

test('draws one time for each frame of the film, and marks the player only from the first drawing on', () => {
  const p = player()
  expect(p.root).not.toHaveAttribute('data-glass') // the CSS buttons until then: no flash
  frames(30)
  expect(p.root).toHaveAttribute('data-glass')
  expect(p.canvas.hidden).toBe(false)
  expect(p.on.live).toHaveBeenCalledExactlyOnceWith(true)
  gl.draw.mockClear(); gl.take.mockClear()
  for (let i = 0; i < 10; i++) p.film()
  expect(gl.draw).toHaveBeenCalledTimes(10)
  expect(gl.take).toHaveBeenCalledTimes(10)
})

test('a picture that stands still is not drawn again, and no frame loop runs', () => {
  const p = player()
  frames(30)
  gl.draw.mockClear()
  frames(60)
  expect(gl.draw).not.toHaveBeenCalled()
  expect(vi.getTimerCount()).toBe(0)
  p.glass.setLook({ ...BALANCED, blur: 90 })
  frames(3)
  expect(gl.draw).toHaveBeenCalledTimes(1)
})

test('nothing runs with the buttons hidden: no frames are asked for, and the canvas is gone', () => {
  const p = player()
  frames(30)
  p.show('0')
  frames(30)
  expect(p.watched()).toBe(false)
  expect(p.canvas.hidden).toBe(true)
  expect(vi.getTimerCount()).toBe(0)
  p.show('1')
  frames(30)
  expect(p.watched()).toBe(true)
  expect(p.canvas.hidden).toBe(false)
})

test('a film that may not be read gives the plain buttons, and the next film is tried', () => {
  gl.refuse = true
  const p = player()
  frames(30)
  expect(p.root).not.toHaveAttribute('data-glass')
  expect(p.watched()).toBe(false)
  expect(p.on.limit).not.toHaveBeenCalled() // the film's fault, not the device's
  gl.refuse = false
  p.newVideo()
  frames(30)
  expect(p.root).toHaveAttribute('data-glass')
})

test('an empty first frame, as Safari gives before the film plays, is not the end: the next one is tried', () => {
  gl.empty = 3
  const p = player()
  frames(30)
  for (let i = 0; i < 3; i++) p.film()
  expect(p.root).toHaveAttribute('data-glass')
  expect(p.on.limit).not.toHaveBeenCalled()
})

test('a browser that gives only empty frames is not asked for ever', () => {
  gl.empty = Infinity
  const p = player()
  frames(30)
  for (let i = 0; i < 60; i++) p.film()
  expect(p.root).not.toHaveAttribute('data-glass')
  expect(p.watched()).toBe(false)
})

test('without WebGL, and when drawing is too slow, it gives up and says why', () => {
  gl.fail = true
  expect(player().on.limit).toHaveBeenCalledExactlyOnceWith('unsupported')
  gl.fail = false
  gl.ms = [20]
  const p = player()
  frames(3)
  for (let i = 0; i < 60; i++) p.film()
  expect(p.on.limit).toHaveBeenCalledExactlyOnceWith('slow')
  expect(p.root).not.toHaveAttribute('data-glass')
  expect(gl.dispose).toHaveBeenCalled()
})

test('the frames that the film loses are laid to the glass only when it was drawn', () => {
  for (const [hidden, shown, verdict] of [[0, 0.3, true], [0.3, 0, false], [0.3, 0.3, false]] as const) {
    const p = player()
    const film = (n: number, share: number) => { for (let i = 0; i < n; i++) { p.counts.total++; p.counts.dropped += share; p.film() } }
    frames(3)
    // Each showing is shorter than the two windows that a verdict needs.
    for (let i = 0; i < 4; i++) {
      film(60, shown)
      p.show('0')
      frames(12)
      film(60, hidden)
      p.show('1')
      frames(12)
    }
    expect(p.on.limit.mock.calls, `${hidden} hidden, ${shown} shown`).toEqual(verdict ? [['slow']] : [])
    p.glass.stop()
  }
})

test('a lost context gives the plain buttons until it is back, and the third loss is the last', () => {
  const p = player()
  const lose = () => p.canvas.dispatchEvent(new Event('webglcontextlost', { cancelable: true }))
  for (let i = 0; i < 2; i++) {
    frames(30)
    expect(p.root).toHaveAttribute('data-glass')
    expect(lose()).toBe(false) // prevented, so that the browser restores it
    expect(p.root).not.toHaveAttribute('data-glass')
    p.canvas.dispatchEvent(new Event('webglcontextrestored'))
  }
  frames(30)
  lose()
  expect(p.on.limit).toHaveBeenCalledExactlyOnceWith('unsupported')
})

test('stop leaves the player as it was', () => {
  const p = player()
  frames(30)
  p.glass.stop()
  expect(p.root).not.toHaveAttribute('data-glass')
  expect(p.place).toBeEmptyDOMElement()
  expect(p.watched()).toBe(false)
  p.show('1')
  expect(vi.getTimerCount()).toBe(0)
})

test('a second start in the same place, as in StrictMode, has a canvas of its own', () => {
  const p = player()
  p.glass.stop()
  const second = startGlass(p.place, p.source, { hosts: [p.root], fades: null }, BALANCED, p.on)
  expect(p.place.querySelectorAll('canvas')).toHaveLength(1)
  expect(p.place.querySelector('canvas')).not.toBe(p.canvas) // `dispose` lost the context of the first one for good
  second.stop()
})
