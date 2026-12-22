import { ApiError, describeError, unreachableClass, unreachableText } from '@kow/shared'
import type { SignInProvider, SignInProviderInput } from '../api/queries/signInProviders'
import { NETWORK_PATH } from '../components/navItems'

export const DEFAULT_SCOPES = 'openid profile email'
export const LABEL_MAX = 40

/** The registry name of the public URL setting, for a link from search (`?setting=`). */
export const PUBLIC_URL_SETTING = 'admin.settings.server.public_url'
export const PUBLIC_URL_LINK = `${NETWORK_PATH}?setting=${PUBLIC_URL_SETTING}`

export type UnknownUsers = SignInProviderInput['unknown_users']

/** What the provider form holds. The client secret is empty until the admin types one: empty keeps the stored one. */
export interface Draft {
  label: string
  issuer: string
  clientId: string
  clientSecret: string
  scopes: string
  unknownUsers: NonNullable<UnknownUsers>
  allowHttp: boolean
  caCert: string
  enabled: boolean
}

export function draftOf(provider?: SignInProvider): Draft {
  return {
    label: provider?.label ?? '',
    issuer: provider?.issuer ?? '',
    clientId: provider?.client_id ?? '',
    clientSecret: '',
    scopes: provider?.scopes ?? DEFAULT_SCOPES,
    unknownUsers: provider?.unknown_users ?? 'refuse',
    allowHttp: provider?.allow_http ?? false,
    caCert: provider?.ca_cert ?? '',
    enabled: provider?.enabled ?? false,
  }
}

/** Whether the form differs from the stored provider. A typed secret is a change. */
export function changed(draft: Draft, provider?: SignInProvider): boolean {
  const stored = draftOf(provider)
  return (Object.keys(draft) as (keyof Draft)[]).some((key) => draft[key] !== stored[key])
}

/** The fields the form shows, by the name moss gives in `details.field`. */
export type FieldName = 'label' | 'issuer' | 'client_id' | 'client_secret' | 'scopes' | 'unknown_users' | 'allow_http' | 'ca_cert'

/** A refusal: under the field it names, else above the buttons. `publicUrl` adds a link to the public URL setting. */
export interface Refusal { field?: FieldName; text: string; publicUrl?: boolean }

const PUBLIC_URL_TEXT = 'Set the public URL first. The provider sends people back to this address after they sign in.'

/** The input to send, or the refusal kow finds first. */
export function inputOf(draft: Draft, provider?: SignInProvider): { input: SignInProviderInput } | { refusal: Refusal } {
  const label = draft.label.trim()
  const issuer = draft.issuer.trim()
  if (!label) return { refusal: { field: 'label', text: 'Type a label. The sign-in button shows it.' } }
  if (label.length > LABEL_MAX) return { refusal: { field: 'label', text: `Use ${LABEL_MAX} characters or fewer.` } }
  if (!issuer) return { refusal: { field: 'issuer', text: 'Type the issuer URL of the provider.' } }
  const unknownUsers = draft.unknownUsers
  return {
    input: {
      label,
      issuer,
      client_id: draft.clientId.trim(),
      // Left out, moss keeps the stored secret.
      ...(draft.clientSecret ? { client_secret: draft.clientSecret } : {}),
      scopes: draft.scopes.trim() || DEFAULT_SCOPES,
      unknown_users: unknownUsers,
      allow_http: draft.allowHttp,
      ca_cert: draft.caCert.trim() || null,
      enabled: draft.enabled,
      // PUT replaces every field: keep the button order.
      ...(provider ? { position: provider.position } : {}),
    },
  }
}

const FIELDS: readonly string[] = ['label', 'issuer', 'client_id', 'client_secret', 'scopes', 'unknown_users', 'allow_http', 'ca_cert']

/** Removing a way to sign in that the admin, or the last admin who can sign in, needs. */
export const LAST_ADMIN_WAY_IN = 'Set a password first. Without this, you or the last admin could not sign in.'

/** The line for a failed removal of a way to sign in. */
export const removalText = (error: unknown) =>
  error instanceof ApiError && error.code === 'last_sign_in_method' ? LAST_ADMIN_WAY_IN : describeError(error, '').message

/** moss's refusal of a save, on the field it names. */
export function refusalFor(error: unknown, label: string): Refusal {
  if (error instanceof ApiError) {
    switch (error.code) {
      case 'invalid_provider_field': {
        const field = (error.details as { field?: unknown } | undefined)?.field
        return { field: typeof field === 'string' && FIELDS.includes(field) ? (field as FieldName) : undefined, text: error.message }
      }
      case 'provider_label_taken': return { field: 'label', text: 'A different provider has this label.' }
      case 'issuer_taken': return { field: 'issuer', text: 'A different provider uses this issuer.' }
      case 'issuer_has_links': return { field: 'issuer', text: 'People linked accounts from this issuer, so the issuer cannot change. To use a different issuer, add a new provider.' }
      case 'secret_required': return { field: 'client_secret', text: 'Type the client secret again. A saved secret goes only to the issuer address it was saved with.' }
      case 'last_sign_in_method': return { text: LAST_ADMIN_WAY_IN }
      case 'public_url_required': return { text: PUBLIC_URL_TEXT, publicUrl: true }
      case 'signin_provider_unreachable': return { text: `kownip cannot turn on ${label || 'the provider'}. ${unreachableText(unreachableClass(error))}` }
    }
  }
  return { text: describeError(error, '').message }
}

export type TestAnswer = { issuer: string; signing_keys: number }

/** The line for a passing test. */
export function testText(answer: TestAnswer): string {
  return `Found ${answer.issuer}: sign-in page, token endpoint and ${answer.signing_keys === 1 ? '1 signing key' : `${answer.signing_keys} signing keys`}.`
}

/** The line for a failed test. */
export function testFailText(error: unknown): string {
  const cls = unreachableClass(error)
  return cls !== undefined ? `The test failed. ${unreachableText(cls)}` : `The test failed. ${describeError(error, '').message}`
}

/** The host of an issuer URL, for a card. The whole text when it is not a URL. */
export function issuerHost(issuer: string): string {
  try {
    return new URL(issuer).host || issuer
  } catch {
    return issuer
  }
}

/** The count in a 409 `provider_has_dependents`, else undefined. */
export function dependentsOf(error: unknown): number | undefined {
  if (!(error instanceof ApiError) || error.code !== 'provider_has_dependents') return undefined
  const count = (error.details as { count?: unknown } | undefined)?.count
  return typeof count === 'number' ? count : 1
}

export const UNKNOWN_CHOICES: { value: NonNullable<UnknownUsers>; label: string; hint: string }[] = [
  { value: 'refuse', label: 'Refuse', hint: 'Only people who linked their account in Sign-in & security can sign in.' },
  { value: 'pending', label: 'Wait for approval', hint: 'kownip makes a locked account. You approve it on the Users page.' },
  { value: 'create', label: 'Allow all', hint: 'Anyone with an account at this provider can sign in at once.' },
]

export const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`
