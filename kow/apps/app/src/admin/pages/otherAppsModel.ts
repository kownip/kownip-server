/* Pure logic of the pages that let other apps in: Access keys, .strm export, WebDAV, the local mount, Jellyfin Apps and
   SABnzbd Apps. */
import { ApiError, describeError } from '@kow/shared'
import type { AccessKey } from '../api/queries/otherApps'
import { settingLabel } from './settingsModel'

export const PUBLIC_URL_KEY = 'KOWNIP_SERVER_PUBLIC_URL'
export const STRM_KEYS = {
  enabled: 'KOWNIP_EXPORT_STRM_ENABLED',
  dir: 'KOWNIP_EXPORT_STRM_DIR',
  key: 'KOWNIP_EXPORT_STRM_KEY',
  baseUrl: 'KOWNIP_EXPORT_STRM_BASE_URL',
  files: 'KOWNIP_EXPORT_STRM_FILES',
} as const
export const WEBDAV_KEY = 'KOWNIP_EXPORT_WEBDAV_ENABLED'
export const MOUNT_KEYS = {
  nfs: 'KOWNIP_EXPORT_NFS_ENABLED',
  port: 'KOWNIP_EXPORT_NFS_PORT',
  key: 'KOWNIP_EXPORT_MOUNT_KEY',
  path: 'KOWNIP_EXPORT_MOUNT_PATH',
} as const
export const JELLYFIN_KEYS = {
  enabled: 'KOWNIP_EXPORT_JELLYFIN_ENABLED',
  port: 'KOWNIP_EXPORT_JELLYFIN_PORT',
} as const
export const SABNZBD_KEYS = {
  enabled: 'KOWNIP_EXPORT_SABNZBD_ENABLED',
  categories: 'KOWNIP_EXPORT_SABNZBD_CATEGORIES',
} as const
export const HTTP_ADDR_KEY = 'KOWNIP_SERVER_HTTP_ADDR'

/** The words for a setting that a refusal from moss names, where the page that shows it says it in its own way. Any other
    setting goes by its label. */
const NAMES: Record<string, string> = {
  [STRM_KEYS.enabled]: 'the export switch',
  [STRM_KEYS.dir]: 'the folder',
  [STRM_KEYS.key]: 'the access key',
  [STRM_KEYS.baseUrl]: 'the base URL',
  [STRM_KEYS.files]: 'the file choice',
  [PUBLIC_URL_KEY]: 'the public URL',
  [WEBDAV_KEY]: 'the WebDAV switch',
  [MOUNT_KEYS.nfs]: 'the NFS export switch',
  [MOUNT_KEYS.port]: 'the NFS port',
  [MOUNT_KEYS.key]: 'the access key',
  [MOUNT_KEYS.path]: 'the folder',
  [JELLYFIN_KEYS.enabled]: 'the Jellyfin Apps switch',
  [JELLYFIN_KEYS.port]: 'the Jellyfin Port',
  [SABNZBD_KEYS.enabled]: 'the SABnzbd Apps switch',
  [SABNZBD_KEYS.categories]: 'the categories',
}

/** moss's text in plain words: setting names become words, and it reads as a sentence ("KOWNIP_EXPORT_STRM_DIR must
    be an absolute path" is "The folder must be an absolute path."). A setting name in brackets after the words that
    already say it ("the NFS export on (KOWNIP_EXPORT_NFS_ENABLED)") is removed. */
export function plainReason(reason: string): string {
  const words = reason.trim()
    .replace(/\s*\(KOWNIP_[A-Z0-9_]+\)/g, '')
    .replace(/\bKOWNIP_[A-Z0-9_]+\b/g, (name) => NAMES[name] ?? settingLabel(name))
    .replace(/^(?=(must|is|has) )/, 'this ')
  if (!words) return 'kownip refused that value.'
  const sentence = words.charAt(0).toUpperCase() + words.slice(1)
  return /[.!?]$/.test(sentence) ? sentence : `${sentence}.`
}

/** Where a refused settings change belongs, and what to say: `invalid_value` names the setting in `details.key`
    (which can be another setting than the one changed, such as the folder when the export is turned on without one).
    Any other refusal belongs to the setting that was changed. */
export function refusedField(error: unknown, changed: string): { key: string; message: string } {
  if (error instanceof ApiError && error.code === 'invalid_value') {
    const details = error.details as { key?: unknown; reason?: unknown } | undefined
    const key = typeof details?.key === 'string' ? details.key : changed
    return { key, message: plainReason(typeof details?.reason === 'string' ? details.reason : '') }
  }
  if (error instanceof ApiError && error.code === 'invalid_setting') return { key: changed, message: 'kownip does not allow changing this setting.' }
  return { key: changed, message: describeError(error, "Couldn't save the setting").message }
}

/** The server's address for other apps: the public URL when one is set, else the address this page was opened at. */
export function serverAddress(publicUrl: string | undefined, origin: string): string {
  const base = (publicUrl ?? '').trim() || origin
  return base.replace(/\/+$/, '')
}

/** The address to add in a Jellyfin app: the host of the public URL (or of this page) with the port for Jellyfin Apps.
    The port is plain HTTP. */
export function jellyfinAddress(publicUrl: string | undefined, origin: string, port: number): string {
  try {
    return `http://${new URL(serverAddress(publicUrl, origin)).hostname}:${port}`
  } catch {
    return `http://localhost:${port}`
  }
}

/** Whether the listen address `addr` (KOWNIP_SERVER_HTTP_ADDR, such as 127.0.0.1:8080) is reachable only from the computer
    that runs kownip. The port for Jellyfin Apps listens on the same host. */
export function onlyThisComputer(addr: string): boolean {
  const host = addr.trim().replace(/:\d+$/, '').replace(/^\[|\]$/g, '').toLowerCase()
  return host === 'localhost' || host === '::1' || host.startsWith('127.')
}

/** The address of the whole WebDAV share. */
export const davRoot = (publicUrl: string | undefined, origin: string) => `${serverAddress(publicUrl, origin)}/dav/`

/** The address of the libraries in the WebDAV share. */
export const davUrl = (publicUrl: string | undefined, origin: string) => `${davRoot(publicUrl, origin)}library/`

/** What a SABnzbd app asks for, from the server's address: kownip's API is under `/sabnzbd`. */
export function sabnzbdServer(publicUrl: string | undefined, origin: string): { host: string; port: number; ssl: boolean; urlBase: string } {
  const address = serverAddress(publicUrl, origin)
  const ssl = isHttps(address)
  const urlBase = '/sabnzbd'
  try {
    const url = new URL(address)
    return { host: url.hostname, port: Number(url.port) || (ssl ? 443 : 80), ssl, urlBase }
  } catch {
    return { host: address, port: 80, ssl, urlBase }
  }
}

export function isHttps(url: string): boolean {
  try { return new URL(url).protocol === 'https:' } catch { return false }
}

/** The keys a new export can use: those not revoked, by name. */
export const usableKeys = (keys: readonly AccessKey[]) =>
  keys.filter((k) => !k.revoked_at).sort((a, b) => a.name.localeCompare(b.name))

/** A key as it is named in a picker: its name and the user it acts as. */
export const keyLabel = (key: Pick<AccessKey, 'name' | 'username' | 'revoked_at'>) =>
  `${key.name} (${key.username})${key.revoked_at ? ' · revoked' : ''}`
