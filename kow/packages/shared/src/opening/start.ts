// The script that `openingPlugin` puts into the page itself, before everything else: the opening starts with the first picture of
// the page and does not wait for the app or its style sheet. Keep it small, and never let it throw: the app starts after it.
import { applyLook, reducedTransparency } from '../look'
import { reducedMotion } from '../motion/reducedMotion'
import { readScheme } from '../scheme'
import { OPENING_READY } from './ready'
import { OPENING_KEY, playsOpening } from './script'
import { playOpening } from './stage'

/** The tab's memory. Null when the browser refuses it. */
function remember(): string | null {
  try {
    const before = sessionStorage.getItem(OPENING_KEY)
    sessionStorage.setItem(OPENING_KEY, 'seen')
    return before
  } catch {
    return null
  }
}

function start() {
  const [page] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[]
  const plays = playsOpening({
    hash: location.hash, search: location.search, remembered: remember(), reload: page?.type === 'reload', automated: navigator.webdriver,
  })
  if (!plays || typeof document.body.animate !== 'function') return
  applyLook()
  const stage = playOpening({ scheme: readScheme(), still: reducedMotion(), solid: reducedTransparency() })
  document.addEventListener(OPENING_READY, stage.ready, { once: true })
}

try {
  start()
} catch (error) {
  // Without it the app is as it always was.
  document.querySelector('.kownip-opening')?.remove()
  console.error('kownip: the opening did not play', error)
}
