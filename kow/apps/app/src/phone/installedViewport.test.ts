import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { fitInstalledViewport } from './installedViewport'

const PLAIN = 'width=device-width, initial-scale=1.0'
const content = () => document.querySelector<HTMLMetaElement>('meta[name="viewport"]')!.content
let portrait: { matches: boolean; addEventListener: (type: string, run: () => void) => void }
let turned: () => void

beforeEach(() => {
  document.head.innerHTML = `<meta name="viewport" content="${PLAIN}">`
  portrait = { matches: true, addEventListener: (_, run) => { turned = run } }
  vi.stubGlobal('matchMedia', () => portrait)
})
afterEach(() => { Reflect.deleteProperty(navigator, 'standalone'); document.head.innerHTML = ''; vi.unstubAllGlobals() })

test('the installed iPhone app asks for the safe area insets in portrait only', () => {
  Object.defineProperty(navigator, 'standalone', { value: true, configurable: true })
  fitInstalledViewport()
  expect(content()).toBe(`${PLAIN}, viewport-fit=cover`)
  portrait.matches = false
  turned()
  expect(content()).toBe(PLAIN)
  portrait.matches = true
  turned()
  expect(content()).toBe(`${PLAIN}, viewport-fit=cover`)
})

test("Safari's own window keeps its viewport", () => {
  Object.defineProperty(navigator, 'standalone', { value: false, configurable: true })
  fitInstalledViewport()
  expect(content()).toBe(PLAIN)
})
