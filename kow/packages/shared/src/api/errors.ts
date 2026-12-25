import { ApiError, NetworkError, type RequestInfo } from './request'

/** What a screen shows for an error. */
export interface ErrorDescription {
  /** A short heading, such as "Couldn't load the library". */
  title: string
  /** One or two sentences for the person. */
  message: string
  /** `api`: moss answered with an error. `network`: no answer. `unknown`: a bug in kow. */
  kind: 'api' | 'network' | 'unknown'
  /** The moss error code. */
  code?: string
  /** The id moss gave the request. Needed to send the error to the admin. */
  requestId?: string
  /** The HTTP status. */
  status?: number
  /** Seconds to wait before trying again. */
  retryAfter?: number
  /** When it happened. */
  at: Date
  /** The request that failed. */
  request?: RequestInfo
  /** The `details` moss sent. */
  details?: unknown
  /** What kow knows about an error the browser met on its own (a video it could not decode), as lines of text. With
      it the error can be sent to the admin without a request id. */
  context?: string[]
  /** The film, series or episode the error is about. */
  itemId?: string
}

/** A wait as text: "1 second", "30 seconds", "2 minutes". */
export function waitText(seconds: number): string {
  if (seconds < 90) {
    const whole = Math.max(1, Math.round(seconds))
    return whole === 1 ? '1 second' : `${whole} seconds`
  }
  const minutes = Math.round(seconds / 60)
  return minutes === 1 ? '1 minute' : `${minutes} minutes`
}

/** The line for 429 `too_many_attempts` (sign-in, password change). `retryAfter` is moss's Retry-After in seconds. */
export function tooManyAttemptsText(retryAfter?: number): string {
  return retryAfter ? `Too many attempts. Try again in ${waitText(retryAfter)}.` : 'Too many attempts. Try again shortly.'
}

/** Messages for codes where moss's own message is not written for people. */
const CODE_MESSAGES: Partial<Record<string, string>> = {
  internal: 'The server had a problem. Try again. If it happens again, send the error to the admin.',
  unhealthy: 'The server cannot reach its database. Try again later.',
  forbidden: 'You do not have permission to do this.',
  not_implemented: 'This server does not have this feature.',
  transcode_busy: 'The server is busy. Try again in a moment.',
  preparing: 'The server is getting ready to play this file.',
  unsupported_media_type: 'The server could not read the request. Reload the page and try again.',
  forbidden_origin: 'The server refused a request from this address. Open kownip at its usual address and try again.',
}

/** Turns any thrown value into what a screen shows. `fallback` is the title, such as "Couldn't load the queue". */
export function describeError(err: unknown, fallback: string): ErrorDescription {
  if (err instanceof NetworkError) {
    return {
      title: fallback,
      message: err.timedOut
        ? 'The server did not answer in time. Try again.'
        : "Can't reach the server. Check the connection, then try again.",
      kind: 'network',
      status: err.status,
      at: err.at,
      request: err.request,
    }
  }
  if (err instanceof ApiError) {
    let message = CODE_MESSAGES[err.code] ?? err.message
    if (err.retryAfter) message = `${message} Wait ${waitText(err.retryAfter)}, then try again.`
    return {
      title: fallback,
      message: message || 'The server refused the request.',
      kind: 'api',
      code: err.code,
      requestId: err.requestId,
      status: err.status,
      retryAfter: err.retryAfter,
      at: err.at,
      request: err.request,
      details: err.details,
    }
  }
  return {
    title: fallback,
    message: err instanceof Error && err.message ? err.message : 'Something went wrong.',
    kind: 'unknown',
    at: new Date(),
  }
}

/** Copies `text`. The clipboard API needs a secure context (https or localhost); without one this falls back to a
    hidden text area and `execCommand`. Resolves false when both fail, so the caller can offer the download. */
export async function copyText(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard && window.isSecureContext) {
    try {
      await navigator.clipboard.writeText(text)
      return true
    } catch {
      // fall through to the text area
    }
  }
  if (typeof document === 'undefined') return false
  const area = document.createElement('textarea')
  area.value = text
  area.setAttribute('readonly', '')
  area.style.position = 'fixed'
  area.style.opacity = '0'
  // An open modal dialog makes everything outside it inert, so the text area goes into the dialog that has the focus.
  const focused = document.activeElement
  ;(focused?.closest('dialog') ?? document.body).appendChild(area)
  area.select()
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  area.remove()
  if (focused instanceof HTMLElement) focused.focus({ preventScroll: true })
  return ok
}

/** Saves `text` as a file through a temporary link. */
export function downloadText(name: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }))
  const link = document.createElement('a')
  link.href = url
  link.download = name
  document.body.appendChild(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(url), 0)
}
