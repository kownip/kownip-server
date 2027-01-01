import assert from 'node:assert/strict'
import { test } from 'node:test'
import { circles, importsOf } from './import-circles.js'

test('files that reach each other are a circle, a shared file is not', () => {
  const graph = new Map(Object.entries({ page: ['sheet', 'shared'], sheet: ['header'], header: ['page', 'shared'], shared: [], own: ['own'] }))
  assert.deepEqual(circles(graph).map((group) => group.sort()), [['header', 'page', 'sheet'], ['own']])
})

test('only what is imported at run time counts', () => {
  const text = `import type { A } from './a'
import { type B } from './b'
import { type C, d } from './c'
import './e'
export * from './f'
export type { G } from './g'
import React from 'react'`
  assert.deepEqual(importsOf('x.tsx', text), ['./c', './e', './f'])
})
