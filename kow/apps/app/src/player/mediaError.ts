/** A readable summary and the browser's own diagnostic, when it provides one. */
export interface PlaybackFailure {
  message: string
  details?: string
  /** The id moss gave the request that failed, when a request failed (not the browser on its own). */
  requestId?: string
  /** False: the same try gives the same answer, so Retry is not offered. */
  retry?: false
  /** False: there is nothing for an admin to look at, so Report problem is not offered. */
  report?: false
}

/** MediaError codes describe broad failure categories, not a diagnosis of the source file. */
export function mediaFailure(error: Pick<MediaError, 'code' | 'message'> | null): PlaybackFailure {
  const messages: Record<number, string> = {
    1: 'Playback was interrupted before the video could finish loading. Try again.',
    2: 'The video could not be loaded because of a network problem. Check your connection and try again.',
    3: 'The browser could not decode the video or audio stream. The stream may be damaged or incompatible with this device.',
    4: 'The browser could not use this stream. Its format or a required codec may not be supported.',
  }
  if (!error) return { message: 'The browser reported a playback error without explaining the cause. Try again.' }
  const message = messages[error.code] ?? 'The browser reported a playback error without explaining the cause. Try again.'
  const details = [`Media error ${error.code}`, error.message?.trim()].filter(Boolean).join(': ')
  return { message, details }
}
