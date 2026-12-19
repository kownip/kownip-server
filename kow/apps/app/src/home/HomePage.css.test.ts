// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

// Read from disk because vitest blanks imported CSS.
const css = readFileSync(new URL('HomePage.css', import.meta.url), 'utf8')

test('the wide Home page cannot scroll sideways into the carousel neighbours or grow to its widest row', () => {
  expect(css).toMatch(/\.hm:not\(\.hm--embedded\) \{ overflow-x: clip; \}/)
  expect(css).toMatch(/\.hm-loading \{ display: grid; grid-template-columns: minmax\(0, 1fr\); \}/)
})

test('the side margin grows on a wide window, so the body is at most --page-w wide, and the header bar takes it back', () => {
  expect(css).toContain('--page-x: max(var(--page-edge), (100vw - var(--page-w)) / 2);')
  expect(css).toContain('.hm-bar { margin-inline: calc(var(--pad) - var(--page-x)); }')
})

test('in Safari the covered backdrop goes once the new one is in, so the scroll that dims the art does not show it', () => {
  expect(css).toContain('.hero-safari-layer:has(+ .hero-safari-layer.is-entering) { animation: hero-covered var(--dur-base) step-end forwards;')
  expect(css).toContain('@keyframes hero-covered { to { visibility: hidden; } }')
})
