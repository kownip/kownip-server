// @vitest-environment node
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'

const read = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8')

// `.btn` and `.lb-open` weigh the same, so the one that loads later wins. A component sizes its own button only when the
// shared controls load before every component.
test('the shared controls load before every component', () => {
  const imports = [...read('./main.tsx').matchAll(/^import (?:.* from )?'([^']+)'/gm)].map((m) => m[1])
  expect(imports[0]).toBe('@kow/shared/controls.css')
  expect(read('../../../packages/shared/src/styles.css')).not.toMatch(/@import[^;]*controls\.css/)
})
