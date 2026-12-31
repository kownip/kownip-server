import type { ServerSetting, SettingValue } from '../api/queries/settings'
import { formatSize, parseSize } from './sizeModel'

/** moss lists its settings and grows the list, so KOW reads the list and only decides where a key is
    shown. A server key (name, address, data) is shown under General. A key it does not know lands in `maintenance`, with a label made from its name.
    `diagnostics`, `api`, `apps` and `keys` hold no keys: they are tabs that draw their own body (`OWN_PANELS` in
    Settings.tsx). */
export type SettingArea = 'general' | 'network' | 'signin' | 'apps' | 'keys' | 'defaults' | 'playback' | 'metadata' | 'naming' | 'requests' | 'downloads' | 'sharing' | 'tasks' | 'transcoding' | 'logs' | 'segments' | 'maintenance' | 'diagnostics' | 'api'

/** The areas shown on the Playback page rather than under Settings. */
export const PLAYBACK_AREAS: SettingArea[] = ['playback', 'transcoding']
export const LIBRARY_AREAS: readonly SettingArea[] = ['defaults', 'metadata', 'segments', 'naming', 'sharing']
export const JOBS_AREAS: readonly SettingArea[] = ['tasks']
/** The tabs of the Security page: how people sign in, the apps that sign in with kownip, and the access keys. */
export const SECURITY_AREAS: readonly SettingArea[] = ['signin', 'apps', 'keys']

/** The Networking page: the address people use, HTTPS and the proxies in front of the server. */
export const NETWORK_AREAS: readonly SettingArea[] = ['network']

/** Areas shown on another page, not under Settings: the request settings are on Requests, the release limits on Downloads. */
export const OTHER_PAGE_AREAS: readonly SettingArea[] = ['requests', 'downloads']

export const AREAS: { id: SettingArea; title: string; about: string }[] = [
  { id: 'general', title: 'General', about: 'The server\'s own name, and where it keeps things.' },
  { id: 'network', title: 'Networking', about: 'How people and other devices reach this server.' },
  { id: 'signin', title: 'Sign-in', about: 'How people sign in. At least one of passkeys and passwords stays on. A change applies at once.' },
  { id: 'apps', title: 'Apps', about: 'The apps that people sign in to with their kownip account.' },
  { id: 'keys', title: 'Access keys', about: 'Keys that let another app read the library as one user.' },
  { id: 'defaults', title: 'General', about: 'How kownip reads and organises your libraries.' },
  { id: 'playback', title: 'Playback', about: 'Limits on streams and viewers, and how long a playback link stays valid.' },
  { id: 'requests', title: 'Requests', about: 'Whether a request waits for an administrator.' },
  { id: 'downloads', title: 'Downloads', about: 'Which releases kownip downloads by itself, and how often it asks the indexers.' },
  { id: 'metadata', title: 'Metadata', about: 'Where kownip looks up titles, and the keys it uses. Secrets are never sent to kownip; it only says whether one is configured.' },
  { id: 'segments', title: 'Segments', about: 'How kownip finds intros, recaps and credits in the files themselves, so the player can skip them. It reads files in the quiet hours, and never while someone watches.' },
  { id: 'naming', title: 'Naming', about: 'How kownip names movie and episode files and their folders. A library is renamed from its menu on the Library page.' },
  { id: 'sharing', title: 'Sharing', about: 'How other apps read the library: a folder of .strm files, a WebDAV share, a read-only folder on the server, and Jellyfin apps.' },
  { id: 'tasks', title: 'Tasks', about: 'How many background tasks run at once, how long finished jobs and their logs are kept, and how fast kownip may ask TMDB.' },
  { id: 'transcoding', title: 'Transcoding', about: 'How kownip runs FFmpeg and cuts segments.' },
  { id: 'logs', title: 'Logs', about: 'How big the server log may grow, how long it keeps each kind of line, and debug logging. Job logs have their own limits under Tasks. The log itself is on the Logs page.' },
  { id: 'diagnostics', title: 'Diagnostics', about: 'Help for finding out what went wrong.' },
  { id: 'api', title: 'API', about: 'kownip serves its own API reference, so it always matches the version that is running.' },
  { id: 'maintenance', title: 'Maintenance', about: 'Other settings this version of kownip does not yet recognise.' },
]

const RENAMED: [RegExp, string][] = [
  [/^LIBRARY_/, 'LIBRARIES_DEFAULT_'],
  [/^(TASK|JOB)_/, 'JOBS_'],
  [/^(T[MV]DB)_/, 'METADATA_$1_'],
  [/^(SUBTITLE|AUDIO|RESUME)_/, 'PLAYBACK_$1_'],
  [/^HWACCEL/, 'TRANSCODE_HWACCEL'],
  [/^(SEGMENT|FFMPEG)_/, 'TRANSCODE_$1_'],
  [/^(HTTP|DATA|DB|WEB|LOG)_/, 'SERVER_$1_'],
  [/^(SESSION|COOKIE|SETUP)_/, 'ACCOUNTS_$1_'],
  [/^SIGNING_/, 'PLAYBACK_SIGNING_'],
]

/** Use the current spelling to group and label settings from either server version. */
export function settingsKey(key: string): string {
  if (!key.startsWith('MOSS_')) return key
  const name = key.slice('MOSS_'.length)
  for (const [from, to] of RENAMED) {
    if (from.test(name)) return `KOWNIP_${name.replace(from, to)}`
  }
  return `KOWNIP_${name}`
}

/** The registry name of a setting, shown as its key: `KOWNIP_PLAYBACK_LINK_TTL` is `admin.settings.playback.link_ttl`.
    The first word is the settings page; the rest keeps its underscores. */
export function dotKeyOf(key: string): string {
  const [page, ...rest] = settingsKey(key).replace(/^KOWNIP_/, '').toLowerCase().split('_')
  return ['admin.settings', page, rest.join('_')].filter(Boolean).join('.')
}

/** How often the RSS sync runs: a number of minutes, not a schedule text. */
export const RSS_INTERVAL = 'KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES'

/** Which tab a moss key is shown in.`KOWNIP_` is stripped first; the first word left is moss's settings page. An unknown key goes to `maintenance`. */
export function areaOf(setting: Pick<ServerSetting, 'key'>): SettingArea {
  const name = settingsKey(setting.key).replace(/^KOWNIP_/, '')
  if (/^SERVER_(PUBLIC_URL$|TRUSTED_PROXIES$|TLS(_|$))/.test(name) || name.startsWith('LOCAL_DISCOVERY')) return 'network'
  if (name === 'ACCOUNTS_SIGNIN_METHODS' || name.startsWith('SIGNIN_')) return 'signin'
  if (name.startsWith('LIBRARIES_') || name === 'MEDIA_DIR') return 'defaults'
  if (name === 'ACQUISITION_ENABLED') return 'general'
  if (/^ACQUISITION_(MINIMUM_AGE_MINUTES|RETENTION_DAYS|MAXIMUM_SIZE_MB|RSS_INTERVAL_MINUTES|USENET_CACHE_BYTES)$/.test(name)) return 'downloads'
  if (name.startsWith('ACQUISITION_')) return 'requests'
  if (name.startsWith('EXPORT_')) return 'sharing'
  if (/^(PLAYBACK_SIGNING_|ACCOUNTS_COOKIE_|ACCOUNTS_SETUP_)/.test(name) || name === 'METRICS_TOKEN') return 'general'
  if (/^(TRANSCODE_MAX_CONVERSIONS|TRANSCODE_WORK_DIR)$/.test(name) || /^(PLAYBACK_|ACCOUNTS_SESSION_)/.test(name)) return 'playback'
  if (/^METADATA_TMDB_(RATE|BURST|TASK_SHARE)$/.test(name) || name.startsWith('JOBS_')) return 'tasks'
  if (/^(METADATA_|SEARCH_)/.test(name)) return 'metadata'
  if (name.startsWith('TRANSCODE_')) return 'transcoding'
  if (name.startsWith('LOGS_')) return 'logs'
  if (name.startsWith('SEGMENTS_')) return 'segments'
  if (name.startsWith('SERVER_')) return 'general'
  return 'maintenance'
}

/** The settings of other pages that have an effect only with acquisition on. moss leaves the same ones out of its search
    (`ONLY_SETTINGS` in `src/app/acquisition.rs`). */
const ACQUISITION_ONLY: ReadonlySet<string> = new Set([
  'KOWNIP_SEARCH_ONLINE_FOR_USERS', 'KOWNIP_SEARCH_ONLINE_PER_MINUTE', 'KOWNIP_SEARCH_METADATA_MAX_SIZE',
  'KOWNIP_METADATA_EPISODES_WITHOUT_FILES', 'KOWNIP_EXPORT_STRM_FILES',
  'KOWNIP_EXPORT_SABNZBD_ENABLED', 'KOWNIP_EXPORT_SABNZBD_CATEGORIES',
])

/** A setting that has an effect only with acquisition on. The switch itself is not one. */
export const isAcquisitionOnly = (setting: Pick<ServerSetting, 'key'>): boolean =>
  ['requests', 'downloads'].includes(areaOf(setting)) || ACQUISITION_ONLY.has(settingsKey(setting.key))

/** Keys shown when the Advanced switch is off. Everything else, including an unknown key, is advanced. */
export const BASIC_KEYS: ReadonlySet<string> = new Set(['KOWNIP_METADATA_PROVIDER', 'KOWNIP_METADATA_TMDB_API_KEY', 'KOWNIP_METADATA_TVDB_API_KEY', 'KOWNIP_TRANSCODE_WORK_DIR', 'KOWNIP_TRANSCODE_MAX_CONVERSIONS'])

/** moss's `advanced` flag wins when it sends one; otherwise a key is advanced unless it is in BASIC_KEYS. */
export const isAdvanced = (setting: Pick<ServerSetting, 'key'> & { advanced?: boolean }): boolean =>
  setting.advanced ?? !BASIC_KEYS.has(settingsKey(setting.key))

const WORDS: Record<string, string> = {
  TTL: 'TTL', DB: 'database', DSN: 'DSN', HTTP: 'HTTP', TMDB: 'TMDB', TVDB: 'TVDB', API: 'API', FFMPEG: 'FFmpeg',
  MS: '(ms)', ADDR: 'address', DIR: 'folder', DRIVER: 'driver',
}

/** The page word at the start of a key, dropped from a label made from the key when the page name adds nothing
    ("Data Folder", not "Server Data Folder"). `SERVER_NAME` keeps it. */
const PAGE_WORD = /^(SERVER_(?!NAME$)|ACCOUNTS_|METADATA_(?=T[MV]DB_)|PLAYBACK_(?=AUDIO_|SUBTITLE_|RESUME_))/

/** Settings whose key does not read well as a sentence. Everything else is made from its key. */
const LABELS: Record<string, string> = {
  KOWNIP_METADATA_PROVIDER: 'Metadata Server',
  KOWNIP_SERVER_PUBLIC_URL: 'Public URL',
  KOWNIP_LOCAL_DISCOVERY: 'Let Apps Find This Server on the Local Network',
  KOWNIP_LOCAL_DISCOVERY_PORT: 'Search Port',
  KOWNIP_ACCOUNTS_SIGNIN_METHODS: 'Sign-in Methods',
  KOWNIP_SIGNIN_ARTWORK: 'Sign-in Artwork',
  KOWNIP_ACQUISITION_ENABLED: 'Find and Download Media',
  KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES: 'Minimum Age (minutes)',
  KOWNIP_ACQUISITION_RETENTION_DAYS: 'Retention (days)',
  KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB: 'Maximum Size (MB)',
  [RSS_INTERVAL]: 'RSS Sync Interval (minutes)',
  KOWNIP_ACQUISITION_USENET_CACHE_BYTES: 'Usenet Cache Size',
  KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE: 'Library Scan Schedule',
  KOWNIP_SERVER_TIMEZONE: 'Time Zone',
  KOWNIP_SERVER_TLS: 'HTTPS',
  KOWNIP_SERVER_TLS_PORT: 'HTTPS Port',
  KOWNIP_SERVER_TLS_CERT: 'Certificate File',
  KOWNIP_SERVER_TLS_KEY: 'Private Key File',
  KOWNIP_SERVER_TLS_REDIRECT: 'Redirect HTTP to HTTPS',
  KOWNIP_JOBS_WORKERS: 'Background Workers',
  KOWNIP_JOBS_DISK_SLOTS: 'Disk Tasks at Once',
  KOWNIP_JOBS_CPU_SLOTS: 'CPU Tasks at Once',
  KOWNIP_JOBS_TMDB_SLOTS: 'TMDB Tasks at Once',
  KOWNIP_JOBS_AGE_AFTER: 'Raise Waiting Background Tasks After',
  KOWNIP_JOBS_KEEP: 'Finished Jobs Kept',
  KOWNIP_JOBS_MAX_AGE: 'Keep Finished Jobs For',
  KOWNIP_JOBS_LOG_MAX_AGE: 'Keep Job Logs For',
  KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES: 'Media Cache Size',
  KOWNIP_TRANSCODE_CACHE_BYTES: 'Segment Cache Size',
  KOWNIP_TRANSCODE_MAX_CONVERSIONS: 'Video Conversions at Once',
  KOWNIP_TRANSCODE_HWACCEL: 'Hardware Encoder',
  KOWNIP_TRANSCODE_HWACCEL_DEVICE: 'Hardware Device',
  KOWNIP_TRANSCODE_HWACCEL_DECODE: 'Hardware Decode',
  KOWNIP_TRANSCODE_HWACCEL_MAX_SESSIONS: 'Hardware Sessions',
  KOWNIP_TRANSCODE_HWACCEL_PREFER: 'Prefer',
  KOWNIP_METADATA_CHANGES_SCHEDULE: 'Metadata Change Check Schedule',
  KOWNIP_METADATA_SWEEP_SCHEDULE: 'Stored Title Data Sweep Schedule',
  KOWNIP_METADATA_STILLS: 'Full-size Episode Stills',
  KOWNIP_METADATA_STILLS_MAX_SIZE: 'Episode Still Size Limit (GB)',
  KOWNIP_METADATA_STILLS_MAX_AGE: 'Episode Still Age Limit',
  KOWNIP_JOBS_PRUNE_SCHEDULE: 'Job History Prune Schedule',
  KOWNIP_JOBS_SNAPSHOT_SCHEDULE: 'Database Snapshot Schedule',
  KOWNIP_METADATA_TMDB_RATE: 'TMDB Requests per Second',
  KOWNIP_METADATA_TMDB_BURST: 'TMDB Burst Size',
  KOWNIP_METADATA_TMDB_TASK_SHARE: 'TMDB Share for Background Lookups (%)',
  KOWNIP_SEGMENTS_DETECT: 'Intro and Credits Detection',
  KOWNIP_SEGMENTS_QUIET_HOURS: 'Quiet Hours',
  KOWNIP_SEGMENTS_SCHEDULE: 'Detection Schedule',
  KOWNIP_SEGMENTS_NEW_ANYTIME: 'Read New Episodes at Once',
  KOWNIP_SEGMENTS_CREDITS_MODEL: 'Credits Model File',
  KOWNIP_SEGMENTS_INTRODB: 'IntroDB',
  KOWNIP_SEGMENTS_THEINTRODB: 'TheIntroDB',
  KOWNIP_SEGMENTS_ANISKIP: 'AniSkip',
  KOWNIP_SEGMENTS_TRUST_COMMUNITY: 'Trust Community Times',
}

/** `KOWNIP_JOBS_WORKERS` becomes "Background Workers"; a key without a label is spelled out ("Job log entries"). */
export function settingLabel(key: string): string {
  key = settingsKey(key)
  const known = LABELS[key]
  if (known) return known
  return titleCase(key.replace(/^KOWNIP_/, '').replace(PAGE_WORD, '').split('_').map((w) => WORDS[w] ?? w.toLowerCase()).join(' '))
}

const SMALL = new Set(['a', 'an', 'and', 'at', 'for', 'in', 'of', 'on', 'or', 'per', 'the', 'to'])

/** Title case for a label: every word starts with a capital except short joining words, and a word that already
    has a capital inside it ("FFmpeg", "TTL") or starts with punctuation ("(ms)") is left alone. */
export function titleCase(text: string): string {
  return text.split(' ').map((w, i) => (i > 0 && SMALL.has(w)) || !/^[a-z]/.test(w) ? w : w.charAt(0).toUpperCase() + w.slice(1)).join(' ')
}

const DURATION = /^(\d+(\.\d+)?(ns|us|µs|ms|s|m|h))+$/

export type Parsed = { ok: true; value: SettingValue } | { ok: false; message: string }

/** A setting that moss keeps in bytes. It is shown and typed as a size, such as `512M`. */
export const isSize = (setting: Pick<ServerSetting, 'key' | 'type'>): boolean =>
  setting.type === 'integer' && setting.key.endsWith('_BYTES')

/** Read what was typed. moss still has the last word; this only catches what is plainly wrong. */
export function parseDraft(setting: ServerSetting, draft: string): Parsed {
  const text = draft.trim()
  if (isSize(setting)) {
    const bytes = parseSize(text)
    if (bytes === undefined) return { ok: false, message: 'Use a size such as 512M or 2G.' }
    if (!Number.isSafeInteger(bytes)) return { ok: false, message: 'That size is too large.' }
    if (setting.minimum !== undefined && bytes < setting.minimum) {
      return { ok: false, message: `Must be at least ${formatSize(setting.minimum)}.` }
    }
    return { ok: true, value: bytes }
  }
  if (setting.type === 'integer') {
    if (!/^\d+$/.test(text)) return { ok: false, message: 'Enter a whole number.' }
    const n = Number(text)
    if (setting.minimum !== undefined && n < setting.minimum) {
      return { ok: false, message: `Must be at least ${setting.minimum}.` }
    }
    return { ok: true, value: n }
  }
  if (setting.type === 'duration') {
    if (!DURATION.test(text)) return { ok: false, message: 'Use a duration such as 30m or 6h.' }
    return { ok: true, value: text }
  }
  return { ok: true, value: text }
}

/** Text shown for an enum value that reads badly as it is stored. */
export const OPTION_LABELS: Record<string, Record<string, string>> = {
  KOWNIP_METADATA_PROVIDER: { tmdb: 'TMDB', tvdb: 'TVDB', hybrid: 'Hybrid' },
  KOWNIP_SIGNIN_ARTWORK: { forest: 'Forest photo', posters: 'Library posters' },
  KOWNIP_TRANSCODE_MAX_CONVERSIONS: { '0': 'Automatic', '-1': 'No limit' },
}

/** Limits that the server can choose itself: 0 is automatic, -1 is no limit (`LimitInput`). */
export const LIMIT_KEYS: ReadonlySet<string> = new Set(['KOWNIP_TRANSCODE_MAX_CONVERSIONS'])

/** The words for the choices of an enum: its own, or On and Off for one that is only true or false. */
export const optionLabels = (setting: Pick<ServerSetting, 'key' | 'type' | 'options'>): Record<string, string> | undefined =>
  OPTION_LABELS[settingsKey(setting.key)]
  ?? (setting.type === 'enum' && setting.options?.every((option) => option === 'true' || option === 'false') ? { true: 'On', false: 'Off' } : undefined)

/** Where a person gets their own key for a provider. */
export const KEY_HELP: Record<string, { name: string; href: string }> = {
  KOWNIP_METADATA_TMDB_API_KEY: { name: 'TMDB', href: 'https://www.themoviedb.org/settings/api' },
  KOWNIP_METADATA_TVDB_API_KEY: { name: 'TVDB', href: 'https://thetvdb.com/api-information' },
}

/** Keys moss may ship its own value for: the choice is "use the provided key" or "bring your own". */
export const PROVIDED_KEYS: ReadonlySet<string> = new Set(['KOWNIP_METADATA_TMDB_API_KEY'])

/** Which metadata servers a key belongs to, so a key is only offered when the chosen server (or Hybrid) uses it. */
export const KEY_SERVERS: Record<string, string> = { KOWNIP_METADATA_TMDB_API_KEY: 'tmdb', KOWNIP_METADATA_TVDB_API_KEY: 'tvdb' }

/** Whether a key row is shown for the chosen server: its own server, or Hybrid, which uses both. An unknown value shows both. */
export const keyShownFor = (key: string, provider: string): boolean =>
  provider === 'hybrid' || !(provider in { tmdb: 1, tvdb: 1 }) || KEY_SERVERS[key] === provider

/** A secret's state in words: a key already in the environment or built into moss is "Default", one saved here is "Configured". */
export function secretState(setting: Pick<ServerSetting, 'set' | 'source'>): { label: string; tone: 'positive' | 'neutral'; title?: string } {
  if (!setting.set) return { label: 'Not set', tone: 'neutral' }
  if (setting.source === 'stored') return { label: 'Configured', tone: 'positive' }
  return { label: 'Default', tone: 'positive', title: setting.source === 'env' ? 'Set in the environment when kownip started' : 'The key that comes with kownip' }
}

/** A value or default of a setting, as the page shows it. */
export const settingText = (setting: ServerSetting, value: ServerSetting['value'] | ServerSetting['default']): string =>
  isSize(setting) && typeof value === 'number' ? formatSize(value) : String(value ?? '')

export const draftOf = (setting: ServerSetting) => settingText(setting, setting.value)

/** Where the value in effect comes from, in words. */
export const SOURCE_LABEL = { file: '', stored: '', env: 'From environment', default: '' } as const
