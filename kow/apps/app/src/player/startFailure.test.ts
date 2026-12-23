import { expect, test } from 'vitest'
import { ApiError, NetworkError } from '@kow/shared'
import { PrepareTimeout } from './preparing'
import { UNAVAILABLE, startFailure } from './startFailure'

const api = (status: number, code: string, details?: unknown) => new ApiError(status, code, `moss says ${code}`, details)

// Every answer of `POST /items/{id}/playback` that is not a stream (crates/playback/src/start), and what the player makes of it:
// the words that must be there, and which of Retry and Report problem it offers.
test.each<[string, unknown, RegExp, boolean, boolean]>([
  ['no such title, or no access to it', api(404, 'not_found'), /^This title is not available to you, or it was removed\.$/, false, false],
  ['the file of the choice is gone', api(404, 'not_found', { resource: 'file' }), /file that you chose is not there/, false, false],
  ['the file is gone', api(404, 'file_not_found'), /file that you chose is not there/, false, false],
  ['signed out', api(401, 'unauthenticated'), /signed out/, false, false],
  ['another origin', api(403, 'forbidden_origin'), /Open kownip at its usual address/, false, true],
  ['no such audio track', api(400, 'invalid_audio'), /does not have the track/, false, true],
  ['no such subtitle track', api(400, 'invalid_subtitle'), /does not have the track/, false, true],
  ...['invalid_profile', 'invalid_preferences', 'invalid_quality', 'invalid_client_name', 'invalid_client_version', 'invalid_json'].map((code): [string, unknown, RegExp, boolean, boolean] => [code, api(400, code), /refused the request.*Reload/, false, true]),
  ['body_too_large', api(413, 'body_too_large'), /refused the request/, false, true],
  ['unsupported_media_type', api(415, 'unsupported_media_type'), /refused the request/, false, true],
  ['no file', api(409, 'no_playable_file'), /no file that can be played/, false, true],
  ['not probed', api(409, 'not_probed'), /not read this file yet/, true, true],
  ['the probe failed', api(422, 'probe_failed'), /can't read this file/, true, true],
  ['no form that the device plays', api(422, 'cannot_play'), /^moss says cannot_play$/, false, true],
  ['a broken download', api(422, 'invalid_stream_layout'), /Grab it again/, false, true],
  ['the engine stopped', api(503, 'source_unavailable', { reason: 'engine_stopped' }), /isn't running/, true, true],
  ['the provider is down', api(503, 'source_unavailable', { reason: 'provider_unreachable' }), /can't be reached right now/, true, true],
  ['the provider was removed', api(503, 'source_unavailable', { reason: 'provider_removed' }), /no longer set up/, false, true],
  ['the torrent was removed', api(503, 'source_unavailable', { reason: 'torrent_removed' }), /no longer in kownip's torrent client/, false, true],
  ['too many transcodes', api(503, 'transcode_busy'), /converts too many videos/, true, true],
  ['still preparing after the limit', new PrepareTimeout(), /too long to prepare/, true, true],
  ['the request came too slowly', api(408, 'body_timeout'), /took too long/, true, true],
  ['an error in the server', api(500, 'internal'), /server had an error/, true, true],
  ['a new 5xx', api(507, 'new_code'), /server had an error/, true, true],
  ['a new 4xx', api(418, 'new_code'), /refused the request/, false, true],
  ['no answer', new NetworkError('x'), /can't be reached/, true, true],
  ['no answer in time', new NetworkError('x', undefined, undefined, true), /did not answer in time/, true, true],
  ['an answer that is not a stream', new TypeError('x'), /can't use the answer/, false, true],
])('%s', (_, err, text, retry, report) => {
  const failed = startFailure(err, 'movie')
  expect(failed.message).toMatch(text)
  expect({ retry: failed.retry !== false, report: failed.report !== false }).toEqual({ retry, report })
})

test('without acquisition a file that streams on demand cannot come back by a retry', () => {
  expect(startFailure(api(503, 'source_unavailable', { reason: 'engine_stopped' }), 'movie', true)).toEqual({ message: 'This movie streams on demand, which is turned off on this server.', retry: false })
})

test('the answer for a title that does not exist and for one that is not allowed is the same, without a code', () => {
  expect(startFailure(api(404, 'not_found'), undefined)).toEqual(UNAVAILABLE)
})
