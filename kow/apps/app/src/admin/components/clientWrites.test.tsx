import { expect, test } from 'vitest'
import { folderNote } from './clientWrites'

test('a folder moss can read is just readable', () => {
  expect(folderNote(true, true)).toBe('kownip can read it')
  expect(folderNote(true, false)).toBe('kownip can read it')
})

test("an unreadable folder of an external client points at the client's Path mappings", () => {
  expect(folderNote(false, false)).toBe('kownip cannot read it; map the folder in Path Mappings')
})

test('an unreadable folder of a built-in engine is a disk problem, not a mapping', () => {
  const note = folderNote(false, true)
  expect(note).toBe('kownip cannot open its own download folder; check the disk and folder permissions')
  expect(note).not.toContain('mapping')
})
