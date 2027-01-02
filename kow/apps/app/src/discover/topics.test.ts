// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { studioName } from './topics'

test('a studio has the same name here as on moss', () => {
  const table = readFileSync(fileURLToPath(new URL('../../../../../crates/search/src/discover/studio.rs', import.meta.url)), 'utf8')
  const studios = [...table.matchAll(/studio\(\s*"([^"]+)",\s*"([^"]+)"/g)].map(([, id, name]) => [id!, name!] as const)
  expect(studios.length).toBeGreaterThan(40)
  expect(studios.map(([id]) => [id, studioName(id)])).toEqual(studios)
})
