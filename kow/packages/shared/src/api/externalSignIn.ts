/* Sign-in with an outside OpenID Connect provider (Pocket ID, Authelia, Authentik). moss gives the provider's address,
   the browser goes there, and the provider sends the browser back to moss. moss then sets the session cookie and
   loads the app again, so the next boot of `AuthProvider` finds the session with `getMe`. A refusal comes back as a
   code in the route query: `signin_error` on `/login`, `link_error` on `/preferences/security`. */
import { api } from './client'
import { ApiError } from './request'
import { describeError, waitText } from './errors'
import type { ServerInfo } from './passkeys'

/** One "Sign in with <label>" button. */
export type SignInProvider = NonNullable<ServerInfo['signin']>['providers'][number]

/** The providers that are on, in button order. Empty while moss has not answered or lists none. */
export const signInProviders = (info: ServerInfo | undefined): SignInProvider[] => info?.signin?.providers ?? []

/** Asks moss for the provider's sign-in address. `next` is the app route to open after the sign-in. */
export const startExternalSignIn = (id: string, next: string) =>
  api.post('/api/v1/auth/external/{id}/start', { path: { id }, body: { next } })

/** Sends the whole page to the provider. Only an http or https address is used. False when the address is not one. */
export function leaveForProvider(address: string): boolean {
  let url: URL
  try {
    url = new URL(address)
  } catch {
    return false
  }
  if (url.protocol !== 'https:' && url.protocol !== 'http:') return false
  window.location.assign(url.href)
  return true
}

/** The text for a provider that could not be used: the `details.class` of 502 `signin_provider_unreachable`, or the
    last error in a provider's status. Nothing that the provider sent is in it. */
export function unreachableText(cls: string | null | undefined): string {
  const status = /^http_status (\d+)$/.exec(cls ?? '')
  if (status) return `The provider answered with HTTP status ${status[1]}.`
  switch (cls) {
    case 'timeout': return 'The provider did not answer in time.'
    case 'dns': return 'kownip cannot find the host name of the issuer.'
    case 'tls': return 'kownip does not trust the certificate of the provider. Add its CA certificate, or use a certificate that browsers trust.'
    case 'connect': return 'kownip cannot connect to the provider.'
    case 'refused_address': return 'kownip may not connect to this address.'
    case 'insecure_http': return 'The provider uses plain http. Turn on "Allow plain HTTP" only for a provider on your home network.'
    case 'too_large': return 'The answer from the provider is too large.'
    case 'not_json': return 'The answer from the provider is not JSON. Make sure that the issuer is correct.'
    case 'issuer_mismatch': return 'The provider gives a different issuer. Use the issuer exactly as the provider shows it.'
    case 'no_signing_keys': return 'The provider shows no signing keys.'
    case 'bad_url': return 'The provider gave an address that is not valid.'
    default: return 'kownip cannot use the provider.'
  }
}

/** The `details.class` of a 502 `signin_provider_unreachable`, else undefined. */
export function unreachableClass(err: unknown): string | undefined {
  if (!(err instanceof ApiError) || err.code !== 'signin_provider_unreachable') return undefined
  const cls = (err.details as { class?: unknown } | undefined)?.class
  return typeof cls === 'string' ? cls : ''
}

/** The text for a start that moss refused (the sign-in button, or Link in Sign-in & Security). `label` names the
    provider. */
export function startErrorText(err: unknown, label: string): string {
  if (err instanceof ApiError) {
    switch (err.code) {
      case 'public_url_mismatch': {
        const at = (err.details as { public_url?: unknown } | undefined)?.public_url
        return typeof at === 'string' && at ? `Open kownip at ${at} to sign in with ${label}.` : `Open kownip at its public address to sign in with ${label}.`
      }
      case 'signin_provider_off': return `Sign-in with ${label} is turned off.`
      case 'not_found': return `Sign-in with ${label} is not available now.`
      case 'public_url_required': return `Sign-in with ${label} is not available. The server has no public URL.`
      case 'rate_limited': return err.retryAfter ? `Too many sign-in attempts from this device. Try again in ${waitText(err.retryAfter)}.` : 'Too many sign-in attempts from this device. Try again in a minute.'
      case 'signin_busy': return 'Too many sign-ins are in progress. Try again in a minute.'
      case 'signin_provider_unreachable': return `kownip cannot reach ${label}. Try again later.`
    }
  }
  return `Could not start the sign-in with ${label}. ${describeError(err, '').message}`
}

/** The codes moss sends back in `signin_error` or `link_error`. */
export const CALLBACK_CODES = [
  'signin_expired', 'signin_cancelled', 'signin_provider_error', 'signin_invalid_response', 'signin_provider_off',
  'signin_unknown_account', 'signin_pending_approval', 'account_disabled', 'link_taken', 'link_session_ended',
] as const

/** The text for a refused sign-in or link. `label` names the provider; with no label the text says "the provider".
    An unknown code gets a general text. */
export function callbackErrorText(code: string, label?: string): string {
  const name = label || 'the provider'
  const subject = label || 'The provider'
  switch (code) {
    case 'signin_expired': return 'The sign-in took too long, or it started in a different browser. Try again.'
    case 'signin_cancelled': return 'The sign-in was cancelled.'
    case 'signin_provider_error': return `${subject} could not sign you in. Try again later.`
    case 'signin_invalid_response': return `kownip cannot check the answer from ${name}. Ask the server admin to look at the provider settings.`
    case 'signin_provider_off': return `Sign-in with ${name} is turned off.`
    case 'signin_unknown_account': return `No kownip account uses this ${label ? `${label} ` : ''}account. Sign in a different way and link it in Sign-in & Security, or ask the server admin for a sign-in link.`
    case 'signin_pending_approval': return 'kownip made your account. The server admin must approve it before you can sign in.'
    case 'account_disabled': return 'This account is disabled. Ask the server admin.'
    case 'link_taken': return `That ${label ? `${label} ` : ''}account is linked to a different kownip account.`
    case 'link_session_ended': return 'You were signed out before the link was complete. Sign in and try again.'
    default: return 'The sign-in did not work. Try again.'
  }
}
