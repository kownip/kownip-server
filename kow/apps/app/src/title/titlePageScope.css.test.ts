// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

// Every stylesheet of the client is in one bundle, so a rule in a title page file reaches every screen. A rule on a
// shared class (.hero-actions, .btn) must also name something of the title page.

// Read from disk because vitest blanks imported CSS.
const css = readFileSync(new URL('TitleDetail.css', import.meta.url), 'utf8')

/** The selectors of every style rule: comments, keyframes and at-rule preludes are not selectors. */
function selectors(sheet: string): string[] {
  const rules = sheet.replace(/\/\*[\s\S]*?\*\//g, '').replace(/@keyframes[^{]*\{(?:[^{}]*\{[^{}]*\})*\s*\}/g, '')
  return [...rules.matchAll(/([^{};]+)\{/g)]
    .map((m) => m[1]!.trim())
    .filter((prelude) => !prelude.startsWith('@'))
    // A comma inside parentheses belongs to :is(), :where() or :has().
    .flatMap((list) => list.split(/,(?![^()]*\))/).map((s) => s.trim()))
}

// .td and .td-* are the title page's classes. .quiet is its button style, and title-* its view transitions.
const OWNED = /\.td(?![\w])|\.quiet(?![\w-])|title-/

test('every rule in TitleDetail.css is scoped to the title page or its modals', () => {
  // What :not() excludes does not scope a rule.
  const loose = selectors(css).filter((s) => !OWNED.test(s.replace(/:not\((?:[^()]|\([^()]*\))*\)/g, '')))
  expect(loose).toEqual([])
})
