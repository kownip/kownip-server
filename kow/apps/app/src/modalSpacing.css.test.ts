// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

/* The space in a modal comes from a scale: 8 inside a group, 16 between parts, 24 between groups, 40 between sections
   (TOKENS.md, "Modal spacing"). These are the values that were off the scale before this test. Lower a number when you
   remove one. Never raise one: use `--space-sm`, `--space-md`, `--space-lg` or `--modal-pad`. */
const SHARED = '../../../packages/shared/src/components/'
const OFF_SCALE = {
  [`${SHARED}Drawer.css`]: 8,
  [`${SHARED}ConfirmDialog.css`]: 6,
  [`${SHARED}ConfirmItsYou.css`]: 1,
  [`${SHARED}ErrorDialog.css`]: 8,
  './admin/components/ModalForm.css': 14,
  './title/TitleDialog.css': 21,
  './title/MonitoringDialog.css': 6,
}
const SCALE = [0, 1, 2, 4, 8, 16, 24, 32, 40]

/** The px values of each margin, padding and gap that are not on the scale, with their declaration. */
function offScale(css: string) {
  const declarations = css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/(?:^|[;{\s])((?:margin|padding)[a-z-]*|(?:row-|column-)?gap):([^;}]*)/g)
  return [...declarations].flatMap(([, name, value]) =>
    [...value!.matchAll(/(\d*\.?\d+)px/g)].filter(([, px]) => !SCALE.includes(Number(px))).map(() => `${name}:${value}`))
}

test('finds the values off the scale and lets the scale through', () => {
  expect(offScale('.a { margin: 8px 0 24px; gap: var(--space-sm); width: 13px } /* gap: 7px */ .b { padding-left:14px; row-gap: 6px }')).toEqual(['padding-left:14px', 'row-gap: 6px '])
})

test.each(Object.entries(OFF_SCALE))('%s gets no new spacing off the modal scale', (file, count) => {
  const found = offScale(readFileSync(new URL(file, import.meta.url), 'utf8'))
  expect(found, found.join('\n')).toHaveLength(count)
})
