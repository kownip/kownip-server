// What the player says when moss does not start a stream. Each error code of `POST /items/{id}/playback` has its entry here:
// a true sentence, whether Retry can help, and whether a report to the admin makes sense.
import { ApiError, NetworkError, type ErrorCode } from '@kow/shared'
import type { PlaybackFailure } from './mediaError'
import { PrepareTimeout } from './preparing'
import { sourceUnavailableText, type ItemKind } from './sourceUnavailable'

/** moss gives one answer for a title that does not exist and for one that the person may not see. The text does the same,
    so a link does not tell which titles the server has. */
export const UNAVAILABLE: PlaybackFailure = { message: 'This title is not available to you, or it was removed.', retry: false, report: false }

/** The player sent something that moss refuses: the same request gives the same answer. */
const REFUSED: PlaybackFailure = { message: 'The server refused the request of the player. Reload the page and try again.', retry: false }
const SERVER_ERROR: PlaybackFailure = { message: 'The server had an error and did not start the stream. Try again.' }
const FILE_GONE: PlaybackFailure = { message: 'The file that you chose is not there any more. Go back to the title and play it again.', retry: false, report: false }
const NO_TRACK: PlaybackFailure = { message: 'This file does not have the track that you chose. Choose a different track.', retry: false }

const BY_CODE: Partial<Record<ErrorCode, PlaybackFailure>> = {
  not_found: UNAVAILABLE,
  file_not_found: FILE_GONE,
  unauthenticated: { message: 'You are signed out. Sign in to play this.', retry: false, report: false },
  forbidden_origin: { message: 'The server does not accept requests from this address. Open kownip at its usual address.', retry: false },
  invalid_audio: NO_TRACK,
  invalid_subtitle: NO_TRACK,
  no_playable_file: { message: 'This title has no file that can be played.', retry: false },
  not_probed: { message: 'The server has not read this file yet. Try again in a few minutes.' },
  probe_failed: { message: "The server can't read this file. It can be damaged or incomplete. Try again in 10 minutes." },
  invalid_stream_layout: { message: "This file's download data can't be read, so it can't be played. Grab it again to play.", retry: false },
  transcode_busy: { message: 'The server is busy with other videos. Try again in a few minutes.' },
  body_timeout: { message: 'The request took too long to reach the server. Check your connection and try again.' },
  internal: SERVER_ERROR,
}

/** Sources that come back only when an admin acts. The other ones can come back by themselves. */
const LOST_SOURCES = ['provider_removed', 'torrent_removed']

/** `onDemandOff`: the server has no acquisition, so no engine streams the file. */
export function startFailure(err: unknown, kind: ItemKind, onDemandOff = false): PlaybackFailure {
  if (err instanceof PrepareTimeout) return { message: err.message }
  if (err instanceof NetworkError) {
    return { away: 'silent', message: err.timedOut ? 'The server did not answer in time. Try again.' : "The server can't be reached. Check your connection and try again." }
  }
  if (!(err instanceof ApiError)) return { message: "The player can't use the answer of the server. Reload the page and try again.", retry: false }
  const details = err.details as { reason?: string; resource?: string } | undefined
  const requestId = err.requestId ? { requestId: err.requestId } : {}
  if (err.code === 'source_unavailable') {
    const lost = onDemandOff || LOST_SOURCES.includes(details?.reason ?? '')
    return { message: sourceUnavailableText(err, kind, onDemandOff), ...(lost ? { retry: false } : {}), ...requestId }
  }
  if (err.code === 'cannot_play') return { message: err.message, retry: false, ...requestId }
  if (err.code === 'not_found' && details?.resource === 'file') return { ...FILE_GONE, ...requestId }
  const known = BY_CODE[err.code as ErrorCode]
  // The code is of use only where the sentence does not say everything.
  const code = known && known !== SERVER_ERROR && err.code !== 'invalid_stream_layout' ? {} : { details: err.code }
  return { ...(known ?? (err.status >= 500 ? SERVER_ERROR : REFUSED)), ...code, ...requestId }
}
