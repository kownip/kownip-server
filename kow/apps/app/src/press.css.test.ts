// @vitest-environment node
/// <reference types="node" />
import { globSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'

/* installPress() presses in everything that can be clicked (MOTION.md, "The press"). A component that writes its own with
   `:active` gives its button another press than the rest has, and the next component has none. */
const MOVES = /(?:^|[;{\s])(scale|translate|rotate|transform)\s*:/

/** The selectors with `:active` whose own rule moves something, and those with `[data-pressed]` that scale: installPress() does. */
function ownPresses(css: string) {
  const rules = css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]*(:active\b|\[data-pressed\])[^{}]*)\{([^{}]*)/g)
  return [...rules].filter(([, , mark, body]) => (mark === ':active' ? MOVES : /(?:^|[;{\s])scale\s*:/).test(body!)).map(([, selector]) => selector!.trim())
}

test('finds a press of its own, and lets a colour through', () => {
  // The first three are real ones that were here before.
  expect(ownPresses('.btn:active { transform: translateY(1px); }')).toEqual(['.btn:active'])
  expect(ownPresses('.a { .side-rail-toggle:active { color: red; scale: 0.96; } }')).toEqual(['.side-rail-toggle:active'])
  expect(ownPresses('.dv-tile[data-pressed] { scale: 0.95; } .next[data-pressed] svg { translate: 4px 0 }')).toEqual(['.dv-tile[data-pressed]'])
  expect(ownPresses('.row:active { background: var(--active); transition: scale 1s } .b { scale: 1 } /* .c:active { scale: 1 } */')).toEqual([])
})

test('no stylesheet writes a press of its own: installPress() has it, and [data-pressed] is there for a second part', () => {
  const root = fileURLToPath(new URL('../../../', import.meta.url))
  const files = globSync('{apps/app,packages/shared}/src/**/*.css', { cwd: root })
  expect(files.length).toBeGreaterThan(50)
  // base.css: with reduced motion nothing that is pressed changes its size.
  const found = files.flatMap((file) => ownPresses(readFileSync(root + file, 'utf8')).map((selector) => `${file}: ${selector}`))
    .filter((press) => press !== 'packages/shared/src/styles/base.css: html[data-reduced-motion] :is(:hover, :active)')
  expect(found).toEqual([])
})
