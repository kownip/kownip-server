import { expect, test } from 'vitest'
import { containerUnitFix, containerUnitsDoubleZoom, doublesZoom, heroScale, windowCardScale } from './cardSize'

test('the hero grows more slowly than the cards and stops at 1.2', () => {
  expect(heroScale(windowCardScale(1400, 876))).toBe(1)
  expect(heroScale(1.25)).toBeCloseTo(1.15)
  // A 3440x1440 window: the cards are at 1.6, the hero stops at its cap.
  expect(heroScale(windowCardScale(3440, 1440))).toBe(1.2)
  expect(heroScale(2)).toBe(1.2)
})

test('the probe tells an engine that counts a container unit twice in a zoom from one that does not', () => {
  // Chrome: the probe is as wide as its container. WebKit: it is as wide as the container times the zoom (2).
  expect(doublesZoom(1)).toBe(false)
  expect(doublesZoom(2)).toBe(true)
})

test('an engine that counts the zoom twice gets 1 / the scale, any other gets 1', () => {
  expect(containerUnitFix(false, 1.2)).toBe(1)
  expect(containerUnitFix(true, 1.2)).toBeCloseTo(1 / 1.2)
  expect(containerUnitFix(true, 1)).toBe(1)
})

test('without layout (jsdom gives every box no size) the engine counts as right', () => {
  expect(containerUnitsDoubleZoom()).toBe(false)
  expect(document.body.children).toHaveLength(0) // the probe is removed
})
