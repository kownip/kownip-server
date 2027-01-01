// api/setting-groups.json tells the native apps which group each server setting is in. It must say what this app does.
import { expect, test } from 'vitest'
import { readFileSync } from 'node:fs'
import { areaOf } from './settingsModel'

const read = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8')
const groups = JSON.parse(read('../../../../../../api/setting-groups.json')) as Record<string, string>

/** The keys that the server can write: the properties of `ConfigPatch`. */
function writable(): string[] {
  const schema = /^ {4}ConfigPatch:\n((?: {5,}.*\n|\n)+)/m.exec(read('../../../../../../api/openapi.yaml'))?.[1] ?? ''
  return [...schema.matchAll(/^ {8}(KOWNIP_\w+):/gm)].map(([, key]) => key!)
}

test('the group file has every setting that can be written, and no other, sorted by key', () => {
  const keys = writable()
  expect(keys.length).toBeGreaterThan(100)
  expect(Object.keys(groups)).toEqual(keys.sort())
})

test('the group file puts each setting in the group that this app shows it in', () => {
  const wrong = Object.entries(groups).filter(([key, group]) => areaOf({ key }) !== group)
    .map(([key, group]) => `${key}: ${group} in api/setting-groups.json, ${areaOf({ key })} in this app`)
  expect(wrong).toEqual([])
})
