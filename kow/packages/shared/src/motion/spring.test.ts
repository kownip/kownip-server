import { afterEach, describe, expect, it, vi } from 'vitest'
import { SPRING, glide, glideAt, springAt, springTime } from './spring'

describe('springAt', () => {
  it('starts where it is told, at the speed it is told', () => {
    expect(springAt(80, -300, 0, SPRING.travel)).toEqual({ x: 80, v: expect.closeTo(-300) as number })
  })
  it('its speed is the change of its place', () => {
    for (const t of [0.02, 0.1, 0.3]) {
      const step = 1e-6
      const slope = (springAt(80, 200, t + step, SPRING.settle).x - springAt(80, 200, t, SPRING.settle).x) / step
      expect(springAt(80, 200, t, SPRING.settle).v).toBeCloseTo(slope, 0)
    }
  })
  it.each([['travel', 2], ['settle', 2], ['sheet', 1], ['bouncy', 13]] as const)('%s passes its place by %i percent at most, and is there after springTime', (name, past) => {
    const spring = SPRING[name]
    const end = springTime(100, 0, spring)
    expect(end).toBeLessThan(0.75)
    for (let t = 0; t < 2; t += 0.005) {
      const { x } = springAt(100, 0, t, spring)
      expect(x).toBeGreaterThan(-past)
      if (t > end) expect(Math.abs(x)).toBeLessThanOrEqual(0.3)
    }
  })
})

describe('glide', () => {
  afterEach(() => { Reflect.deleteProperty(HTMLElement.prototype, 'animate') })
  const fake = () => {
    const made = { currentTime: 0, cancel: vi.fn(), onfinish: null }
    const animate = vi.fn<(frames: Keyframe[], options: KeyframeAnimationOptions) => typeof made>(() => made)
    Object.defineProperty(HTMLElement.prototype, 'animate', { configurable: true, value: animate })
    return { made, animate }
  }
  const go = (el: Element, from: number[], speed?: number[]) =>
    glide(el, { from, speed, spring: SPRING.travel, frame: ([x]) => ({ translate: `${x}px` }) })

  it('one that is interrupted goes on from where it is, at its speed', () => {
    const { made, animate } = fake()
    const el = document.createElement('div')
    go(el, [100])
    made.currentTime = 90
    const at = glideAt(el, 1)
    expect(at.from[0]).toBeGreaterThan(5)
    expect(at.from[0]).toBeLessThan(95)
    expect(at.speed[0]).toBeLessThan(-100)
    go(el, at.from, at.speed)
    expect(made.cancel).toHaveBeenCalledOnce()
    const frames = animate.mock.calls[1]![0]
    expect(Number.parseFloat(String(frames[0]!.translate))).toBeCloseTo(at.from[0]!)
    expect(Number.parseFloat(String(frames.at(-1)!.translate))).toBe(0)
  })
  it('does nothing for one that is in its place', () => {
    const { animate } = fake()
    expect(go(document.createElement('div'), [0])).toBeUndefined()
    expect(animate).not.toHaveBeenCalled()
  })
})
