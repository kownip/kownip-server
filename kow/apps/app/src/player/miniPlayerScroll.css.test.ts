// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

// On a phone the card covers most of the width. With `none` here, no swipe that starts on it scrolls the page.
test('a swipe up or down on the mini player scrolls the page', () => {
  const css = readFileSync(new URL('./PlayerHost.css', import.meta.url), 'utf8')
  expect(css).toMatch(/\.pl\[data-mode="mini"\] \{[^}]*touch-action: pan-y;/)
})
