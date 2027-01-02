import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { endReasonText, errorCodeText, refusalText, transcodeReasonText } from './deliveryModel'

const spec = readFileSync('../../../api/openapi.yaml', 'utf8') // from apps/app, where vitest runs

/** The codes of every enum the spec gives to a property with this name and that has this code. */
const codesOf = (name: string, one: string) =>
  [...spec.matchAll(new RegExp(`^ +${name}:\\s*\\{?\\s*type: string,?\\s+enum: \\[([^\\]]+)\\]`, 'gm'))]
    .map((m) => m[1]!.split(',').map((code) => code.trim().replaceAll('"', '')))
    .filter((codes) => codes.includes(one))
    .flat()

test.each([
  ['refusal', codesOf('reason', 'cannot_play'), refusalText],
  ['transcode reason', codesOf('transcode_reason', 'hdr'), transcodeReasonText],
  ['end reason', codesOf('end_reason', 'crashed'), endReasonText],
])('every %s of the spec has words', (_, codes, words) => {
  expect(codes.length).toBeGreaterThan(3)
  for (const code of codes) expect(words(code), code).toMatch(/^[A-Z].* /)
})

test('an error code of a player or an issue reads as words, also one that is not listed', () => {
  expect(errorCodeText('player_failed')).toBe('The player stopped with an error')
  expect(errorCodeText('cannot_play')).toBe(refusalText('cannot_play'))
  expect(errorCodeText('source_unavailable:provider_removed')).toBe(refusalText('source_unavailable'))
  expect(errorCodeText('library_busy')).toBe('Library busy')
})
