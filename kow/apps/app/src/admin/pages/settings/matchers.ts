import { type ServerSetting } from '../../api/queries/settings'
import { settingsKey } from '../settingsModel'

/** The hardware acceleration keys, shown in their own section of the Transcoding tab. */
export const isHardware = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key).startsWith('KOWNIP_TRANSCODE_HWACCEL')

export const isTracks = (s: Pick<ServerSetting, 'key'>) => /^KOWNIP_PLAYBACK_(AUDIO_|SUBTITLE_)/.test(settingsKey(s.key))

export const isResume = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key).startsWith('KOWNIP_PLAYBACK_RESUME_')

export const isProvider = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key) === 'KOWNIP_METADATA_PROVIDER'

export const isApiKey = (s: Pick<ServerSetting, 'key'>) => /^KOWNIP_METADATA_T[MV]DB_API_KEY$/.test(settingsKey(s.key))

export const isStills = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key).startsWith('KOWNIP_METADATA_STILLS')

/** The segment sources that use other people's data: their own section on the Segments settings view. */
export const isCommunity = (s: Pick<ServerSetting, 'key'>) => /^KOWNIP_SEGMENTS_(INTRODB|THEINTRODB|ANISKIP|TRUST_COMMUNITY)$/.test(settingsKey(s.key))

export const isSearch = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key).startsWith('KOWNIP_SEARCH_')

export const isProxy = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key) === 'KOWNIP_SERVER_TRUSTED_PROXIES'

/** The address people use to reach the server. */
export const isPublicUrl = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key) === 'KOWNIP_SERVER_PUBLIC_URL'

/** What lets apps find the server on the local network: their own section on the Networking page. */
export const isDiscovery = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key).startsWith('KOWNIP_LOCAL_DISCOVERY')

/** Which ways to sign in are on: drawn as two switches (SignInMethods). */
export const isSignInMethods = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key) === 'KOWNIP_ACCOUNTS_SIGNIN_METHODS'

export const isStartup = (s: Pick<ServerSetting, 'key'>) => /^(KOWNIP_ACCOUNTS_COOKIE_|KOWNIP_ACCOUNTS_SETUP_)/.test(settingsKey(s.key))

/** The setting that makes the server find and download new media. */
export const isAcquisition = (s: Pick<ServerSetting, 'key'>) => settingsKey(s.key) === 'KOWNIP_ACQUISITION_ENABLED'

/** The HTTPS settings (`KOWNIP_SERVER_TLS`, `_TLS_PORT`, `_TLS_CERT`, `_TLS_KEY`, `_TLS_REDIRECT`): their own section on the Networking page. */
export const isHttps = (s: Pick<ServerSetting, 'key'>) => /^KOWNIP_SERVER_TLS(_|$)/.test(settingsKey(s.key))

/** The setting that turns HTTPS on. */
export const isHttpsSwitch = (key: string) => settingsKey(key) === 'KOWNIP_SERVER_TLS'
