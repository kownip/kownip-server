import { ApiError, describeError } from '@kow/shared'
import type { Library } from '../api/queries/libraries'
import { PASSWORD_HINT, PASSWORD_MAX_BYTES, PASSWORD_MIN, USERNAME_RULE, type User } from '../api/queries/users'

/** What a person can see: everything, specific libraries, or (moss denies by default) nothing yet. */
export type Access =
  | { kind: 'admin' }
  | { kind: 'libraries'; names: string[]; count: number }
  | { kind: 'none' }

export function accessOf(user: User, libraries: Pick<Library, 'id' | 'name'>[]): Access {
  if (user.is_admin) return { kind: 'admin' }
  if (user.library_ids.length === 0) return { kind: 'none' }
  const nameOf = new Map(libraries.map((lib) => [lib.id, lib.name]))
  const names = user.library_ids.flatMap((id) => {
    const name = nameOf.get(id)
    return name ? [name] : []
  })
  return { kind: 'libraries', names, count: user.library_ids.length }
}

export type FilterId = 'all' | 'admins' | 'disabled' | 'none'

export const FILTER_LABEL: Record<FilterId, string> = {
  all: 'All users',
  admins: 'Admins',
  disabled: 'Disabled',
  none: 'No access',
}
export const FILTER_ORDER: FilterId[] = ['all', 'admins', 'disabled', 'none']

export interface UserRow {
  user: User
  access: Access
}

/** A disabled person cannot sign in, so they count as having no access only while enabled. */
export function matchesFilter(row: UserRow, filter: FilterId): boolean {
  switch (filter) {
    case 'all': return true
    case 'admins': return row.user.is_admin
    case 'disabled': return row.user.disabled
    case 'none': return row.access.kind === 'none' && !row.user.disabled
  }
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** The lead line: the count, then the one finding, which is who signs in to an empty server. */
export function leadLine(rows: UserRow[]): string {
  const admins = rows.filter((r) => r.user.is_admin).length
  const empty = rows.filter((r) => r.access.kind === 'none' && !r.user.disabled).length
  const parts = [plural(rows.length, 'user'), plural(admins, 'admin')]
  if (empty > 0) parts.push(`${empty} ${empty === 1 ? 'sees' : 'see'} nothing yet`)
  return parts.join(' · ')
}

export type SortKey = 'name' | 'access' | 'status' | 'created' | 'last'

const ACCESS_RANK = { admin: 0, libraries: 1, none: 2 } as const

export function userSortValue(row: UserRow, key: SortKey): number | string | undefined {
  switch (key) {
    case 'name': return row.user.display_name.toLowerCase()
    case 'access': return ACCESS_RANK[row.access.kind]
    case 'status': return row.user.disabled ? 1 : 0
    case 'created': return row.user.created_at
    // A user who never signed in sorts last in both directions.
    case 'last': return row.user.last_seen_at ?? undefined
  }
}

export const DEFAULT_SORT = { key: 'name' as SortKey, dir: 'asc' as const }

/** A fixed ISO day, as the other tables show dates. */
export const day = (iso: string) => iso.slice(0, 10)

export type FieldName = 'username' | 'display_name' | 'password' | 'email'

/** moss's `invalid_user` can name the field it refused; branch on codes, never on messages. */
export function fieldOf(details: unknown): FieldName | undefined {
  if (typeof details !== 'object' || details === null) return undefined
  const field = (details as { field?: unknown }).field
  return field === 'username' || field === 'display_name' || field === 'password' ? field : undefined
}

export const USERNAME_HINT = '3 to 32 characters: a to z, 0 to 9, dot, underscore or dash.'
export { PASSWORD_HINT }

/** What is wrong with a typed username, or undefined. The rule itself is the field's hint, so these do not repeat it. */
export function usernameProblem(username: string): string | undefined {
  if (!username) return 'Type a username.'
  if (USERNAME_RULE.test(username)) return undefined
  if (/[^a-z0-9._-]/.test(username)) return 'This username has a character that is not allowed.'
  return username.length < 3 ? 'This username is too short.' : 'This username is too long.'
}

/** What is wrong with a new password, or undefined, for a field that shows PASSWORD_HINT. */
export function newPasswordProblem(password: string): string | undefined {
  if (!password) return 'Type a password.'
  if (password.length < PASSWORD_MIN) return 'This password is too short.'
  return new TextEncoder().encode(password).length > PASSWORD_MAX_BYTES ? 'This password is too long.' : undefined
}

export interface Refusal { field?: FieldName; text: string }

/** Branch on `error.code`, never on the message (API.md). Unknown codes still say what happened. */
export function refusalFor(error: unknown): Refusal {
  if (!(error instanceof ApiError)) return { text: describeError(error, '').message }
  switch (error.code) {
    case 'username_taken':
      return { field: 'username', text: 'That username is taken.' }
    case 'invalid_user': {
      const field = fieldOf(error.details)
      // The field's hint says the rule: the refusal says only that the server did not accept it.
      if (field === 'username') return { field, text: 'The server does not accept this username.' }
      if (field === 'display_name') return { field, text: 'Give a display name under 100 characters.' }
      if (field === 'password') return { field, text: 'The server does not accept this password.' }
      return { text: 'The server refused those details.' }
    }
    case 'invalid_email':
      return { field: 'email', text: 'Enter a valid email address.' }
    case 'email_taken':
      return { field: 'email', text: 'Another user has that email.' }
    case 'last_admin':
      return { text: 'This is the only admin who can sign in. First make another user an admin, or set a password for another admin.' }
    case 'forbidden':
      return { text: 'Only admins can change users.' }
    case 'unauthenticated':
      return { text: 'Your session ended. Sign in again.' }
    default:
      return { text: describeError(error, '').message }
  }
}
