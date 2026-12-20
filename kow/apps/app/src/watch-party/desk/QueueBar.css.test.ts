// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

// Read from disk because vitest blanks imported CSS.
const css = readFileSync(new URL('QueueBar.css', import.meta.url), 'utf8')

test("in the dropdown's room view a card with a menu fills its tile, as a card with no menu does", () => {
  // A host's own card is a Menu trigger, so it sits in .menu-wrap and not straight in the tile. Without these two rules it keeps
  // its own width (the wide page's) and runs out of the tile.
  expect(css).toContain('.wp-home[data-place="menu"] .qb-item > .menu-wrap { display: flex; flex: 1; min-width: 0; }')
  expect(css).toContain('.wp-home[data-place="menu"] .qb-item .qb-card { width: 100%; }')
})

test('the scrollbar is the control colour while the row scrolls, and transparent at rest', () => {
  expect(css).toContain('scrollbar-color: transparent transparent;')
  expect(css).toContain('.qb-row[data-scrolling] { scrollbar-color: var(--control) transparent; }')
})
