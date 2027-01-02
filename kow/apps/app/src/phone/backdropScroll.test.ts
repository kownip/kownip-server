import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { backdropDim } from './backdropScroll'

test('the backdrop dims to half over the first half of the hero, and no more', () => {
  expect([-50, 0, 100, 200, 900].map((y) => backdropDim(y, 400))).toEqual([1, 1, 0.75, 0.5, 0.5])
})

// A lagging picture came to rest after the page when a finger stopped a fast scroll.
test('a backdrop of the touch layout moves with the page: none has a place or a transform of its own', () => {
  const css = (file: string) => readFileSync(`src/${file}`, 'utf8')
  const rules = (file: string, layer: string) => css(file).split('\n').filter((line) => line.trimStart().startsWith(`${layer} {`))
  const layers = [...rules('home/PhoneHero.css', '.ph-pic'), ...rules('title/page/TitleTop.css', '.tt-hero > .reel')]
  expect(layers.filter((rule) => rule.includes('bd-dim'))).toHaveLength(2)
  for (const rule of layers) expect(rule).not.toMatch(/bd-lag|transform|translate/)
})
