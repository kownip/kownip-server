// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

// Safari 27: when the player locked the root (`overflow: hidden; height: 100%`), the page under it took no wheel or trackpad
// scroll after the player closed, until the window changed size. The player stops the scroll on itself (PlayerHost.tsx).
test('the full player does not change the scroll of the page', () => {
  const css = readFileSync(new URL('./PlayerHost.css', import.meta.url), 'utf8')
  expect(css).not.toMatch(/\b(html|body)\b[^{}]*\{[^{}]*\b(overflow|height)\b/)
})
