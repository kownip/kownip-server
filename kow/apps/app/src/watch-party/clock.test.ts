import { describe, expect, it } from 'vitest'
import { Clock } from './clock'

// Zero-delay sample with a given offset.
const feed = (c: Clock, offset: number, delay = 10) => {
  const c0 = 1000
  const s1 = c0 + offset + delay / 2
  c.sample(c0, s1, s1, c0 + delay)
}

describe('Clock', () => {

  it('uses the sample with the smallest delay among the last 8', () => {
    const c = new Clock()
    c.sample(0, 100, 100, 50) // delay 50, offset 75
    c.sample(0, 200, 200, 10) // delay 10, offset 195
    c.sample(0, 300, 300, 30)
    expect(c.delay).toBe(10)
    expect(c.offset).toBe(195)
    for (let i = 0; i < 8; i++) c.sample(0, 400, 400, 40)
    expect(c.delay).toBe(40)
  })

  it('refresh keeps samples and wants fast pings', () => {
    const c = new Clock()
    for (let i = 0; i < 5; i++) feed(c, 100)
    expect(c.ready).toBe(true)
    expect(c.wantsFastPings()).toBe(true) // the first samples came in one burst: check them
    for (let i = 0; i < 5; i++) feed(c, 100)
    expect(c.wantsFastPings()).toBe(false)
    c.refresh()
    expect(c.ready).toBe(true)
    expect(c.offset).not.toBe(0)
    expect(c.wantsFastPings()).toBe(true)
  })
})
