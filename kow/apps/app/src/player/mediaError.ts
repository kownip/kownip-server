/** A readable summary and the browser's own diagnostic, when it provides one. */
export interface PlaybackFailure {
  message: string
  details?: string
  /** The id moss gave the request that failed, when a request failed (not the browser on its own). */
  requestId?: string
  /** False: the same try gives the same answer, so Retry is not offered. */
  retry?: false
  /** The server is away (`silent`: no answer), or does not know the session of this stream any more (`forgotten`, as after
      a restart). The same request works once the server is back, so the player repeats it by itself. */
  away?: 'silent' | 'forgotten'
  /** False: there is nothing for an admin to look at, so Report problem is not offered. */
  report?: false
}

/** The connection broke while a stream played. */
export const NETWORK_PROBLEM = 'The video could not be loaded because of a network problem. It goes on by itself when the server answers again.'

/** MediaError codes describe broad failure categories, not a diagnosis of the source file. */
export function mediaFailure(error: Pick<MediaError, 'code' | 'message'> | null): PlaybackFailure {
  const messages: Record<number, string> = {
    1: 'Playback was interrupted before the video could finish loading. Try again.',
    2: NETWORK_PROBLEM,
    3: 'The browser could not decode the video or audio stream. The stream may be damaged or incompatible with this device.',
    4: 'The browser could not use this stream. Its format or a required codec may not be supported.',
  }
  if (!error) return { message: 'The browser reported a playback error without explaining the cause. Try again.' }
  const message = messages[error.code] ?? 'The browser reported a playback error without explaining the cause. Try again.'
  const details = [`Media error ${error.code}`, error.message?.trim()].filter(Boolean).join(': ')
  return { message, details, ...(error.code === 2 && { away: 'silent' as const }) }
}
