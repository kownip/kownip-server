/* What a user saved, in words, for the admin's read-only view. One table says, for each field of each preference
   document, the area it belongs to, its label and how its value reads. A field the table does not know is shown by its
   key and its JSON text, never dropped. */
import { BADGES } from '../../../badges/model'
import type { UserPreferences } from '../../api/queries/users'

export const AREAS = ['Playback', 'Subtitles and languages', 'Appearance', 'Browsing and controls', 'Admin portal', 'Other'] as const
export type Area = (typeof AREAS)[number]

export interface PreferenceLine { area: Area; label: string; value: string }
export interface PreferenceSection {
  area: Area
  lines: PreferenceLine[]
  /** The latest `updated_at` of the documents the lines come from; null when only a count of titles is shown. */
  changedAt: string | null
  note?: string
}

/** Library names by id; null when the libraries could not be read, so an id is shown as it is. */
export type LibraryNames = ReadonlyMap<string, string> | null

type Show = (value: unknown, libraries: LibraryNames) => string

const words = (table: Record<string, string>): Show => (v) => table[String(v)] ?? String(v)
const onOff: Show = (v) => (v === true ? 'On' : v === false ? 'Off' : String(v))
const seconds = (v: unknown) => `${v} ${v === 1 ? 'second' : 'seconds'}`
const percent = (v: unknown) => `${v}%`
const text: Show = (v) => (typeof v === 'string' ? v : JSON.stringify(v))

const languageNames = (() => {
  try { return new Intl.DisplayNames(['en'], { type: 'language' }) } catch { return null }
})()

/** "en" as "English", "pt-BR" as "Brazilian Portuguese". `original` and `none` are the two words moss also accepts. */
export function languageText(code: string): string {
  if (code === 'original') return 'Original audio language'
  if (code === 'none') return 'None'
  try { return languageNames?.of(code) ?? code } catch { return code }
}
const language: Show = (v) => (typeof v === 'string' ? languageText(v) : JSON.stringify(v))

const swipe = words({ none: 'Nothing', play: 'Play', restart: 'Play from the start', watched: 'Mark as watched', search: 'Search' })
const font = words({ sans: 'Sans serif', serif: 'Serif', rounded: 'Rounded', mono: 'Monospace', dyslexia: 'Dyslexia friendly' })
const edge = words({ none: 'None', outline: 'Outline', 'outline-shadow': 'Outline and shadow', shadow: 'Shadow', raised: 'Raised' })

const libraryNames: Show = (v, libraries) => {
  const ids = Array.isArray(v) ? v.map(String) : []
  if (ids.length === 0) return 'None'
  return ids.map((id) => (libraries ? (libraries.get(id) ?? 'A removed library') : id)).join(', ')
}

/** The rows of Home in the user's own order. A library reads as its name, and a collection has no name here. */
const homeRows: Show = (v, libraries) => (Array.isArray(v) ? v.map(String) : []).map((key) => {
  const at = key.indexOf(':')
  const [kind, id] = [key.slice(0, at), key.slice(at + 1)]
  if (kind === 'library') return libraryNames([id], libraries)
  if (kind === 'collection') return `Collection ${id}`
  return HOME_ROWS[id] ?? id
}).join(', ') || 'None'
const HOME_ROWS: Record<string, string> = { continue: 'Continue watching', just_added: 'Just added', top_rated: 'Top rated' }
const badgeNames: Show = (v) => (Array.isArray(v) ? v.map((id) => BADGES.find((badge) => badge.id === id)?.name ?? String(id)).join(', ') || 'None' : String(v))

interface Field { area: Area; label: string; show: Show }

/** Each field as `<key>.<path inside the document>`. `version` is not a choice and is left out. */
const FIELDS: Record<string, Field> = {
  'playback.autoplay_next_episode': { area: 'Playback', label: 'Play next episode automatically', show: onOff },
  'playback.seek_seconds': { area: 'Playback', label: 'Seek interval', show: seconds },
  'playback.quality': { area: 'Playback', label: 'Preferred quality', show: words({ auto: 'Automatic', original: 'Original', '1080p': '1080p', '720p': '720p', '480p': '480p' }) },
  'playback.hide_controls_seconds': { area: 'Playback', label: 'Hide controls after', show: (v) => (v === 0 ? 'Never' : seconds(v)) },
  'playback.skip_buttons': { area: 'Playback', label: 'Skip intro button', show: onOff },
  'playback.remember_volume': { area: 'Playback', label: 'Remember volume', show: onOff },

  'playback.audio.language': { area: 'Subtitles and languages', label: 'Default audio language', show: language },
  'playback.subtitles.mode': { area: 'Subtitles and languages', label: 'Subtitles', show: words({ off: 'Off', foreign_only: 'Foreign audio only', always: 'Always' }) },
  'playback.subtitles.language': { area: 'Subtitles and languages', label: 'Default subtitle language', show: language },
  'audio-language.language': { area: 'Subtitles and languages', label: 'Default audio language', show: language },
  'subtitle-language.language': { area: 'Subtitles and languages', label: 'Default subtitle language', show: language },
  'subtitle-style.preset': { area: 'Subtitles and languages', label: 'Subtitle style preset', show: text },
  'subtitle-style.account.size': { area: 'Subtitles and languages', label: 'Subtitle size', show: (v) => `${v}% of the picture height` },
  'subtitle-style.account.font': { area: 'Subtitles and languages', label: 'Subtitle font', show: font },
  'subtitle-style.account.color': { area: 'Subtitles and languages', label: 'Subtitle colour', show: text },
  'subtitle-style.account.edge': { area: 'Subtitles and languages', label: 'Subtitle edge', show: edge },
  'subtitle-style.account.edgeColor': { area: 'Subtitles and languages', label: 'Subtitle edge colour', show: text },
  'subtitle-style.account.edgeSize': { area: 'Subtitles and languages', label: 'Subtitle edge size', show: text },
  'subtitle-style.account.edgeAngle': { area: 'Subtitles and languages', label: 'Subtitle edge angle', show: (v) => `${v} degrees` },
  'subtitle-style.account.position': { area: 'Subtitles and languages', label: 'Subtitle position', show: percent },
  'subtitle-style.account.overrideEmbedded': { area: 'Subtitles and languages', label: 'Replace the style of embedded subtitles', show: onOff },
  'subtitle-style.account.background.color': { area: 'Subtitles and languages', label: 'Subtitle background colour', show: text },
  'subtitle-style.account.background.opacity': { area: 'Subtitles and languages', label: 'Subtitle background opacity', show: text },
  'subtitle-style.account.background.padding': { area: 'Subtitles and languages', label: 'Subtitle background padding', show: text },

  'appearance.scheme': { area: 'Appearance', label: 'Color palette', show: words({ moss: 'Moss', ocean: 'Ocean', canyon: 'Canyon', nebula: 'Nebula', blossom: 'Blossom' }) },
  'appearance.cardSize': { area: 'Appearance', label: 'Poster size', show: words({ compact: 'Compact', medium: 'Medium', large: 'Large', 'x-large': 'Extra large' }) },
  'appearance.keyboardHelpButton': { area: 'Appearance', label: 'Keyboard help button', show: onOff },
  'appearance.keyboardTipsDisabled': { area: 'Appearance', label: 'Keyboard tips turned off', show: onOff },

  'home.heroBanner': { area: 'Appearance', label: 'Hero banner on Home', show: onOff },
  'home.continueWatching': { area: 'Appearance', label: 'Continue watching on Home', show: onOff },
  'home.rowOrder': { area: 'Appearance', label: 'Row order on Home', show: words({ default: 'Default', custom: 'Custom' }) },
  'home.customOrder': { area: 'Appearance', label: 'Custom order of the Home rows', show: homeRows },

  'browse.pinnedLibraries': { area: 'Browsing and controls', label: 'Libraries pinned to Browse', show: libraryNames },
  'browse.searchView': { area: 'Browsing and controls', label: 'Search results', show: words({ list: 'List', cards: 'Cards' }) },
  'swipe-actions.leftShort': { area: 'Browsing and controls', label: 'Short swipe left', show: swipe },
  'swipe-actions.leftLong': { area: 'Browsing and controls', label: 'Long swipe left', show: swipe },
  'swipe-actions.rightShort': { area: 'Browsing and controls', label: 'Short swipe right', show: swipe },
  'swipe-actions.rightLong': { area: 'Browsing and controls', label: 'Long swipe right', show: swipe },

  'badges.enabled': { area: 'Appearance', label: 'Badges on posters', show: onOff },
  'badges.show': { area: 'Appearance', label: 'Badges to show', show: badgeNames },
  'badges.corner': { area: 'Appearance', label: 'Badge position', show: words({ 'top-left': 'Top left', 'top-right': 'Top right', 'bottom-left': 'Bottom left' }) },
  'badges.look': { area: 'Appearance', label: 'Badge style', show: words({ dark: 'Dark', light: 'Light', accent: 'Accent' }) },

  'admin-portal.refreshSeconds': { area: 'Admin portal', label: 'Refresh the lists', show: (v) => (v === 0 ? 'Off' : `Every ${seconds(v)}`) },
  'admin-portal.showAdvancedSettings': { area: 'Admin portal', label: 'Show advanced settings', show: onOff },
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** The leaves of a document as `[path, value]`. An array is one leaf. */
function leaves(value: unknown, path: string[] = []): [string[], unknown][] {
  if (!isObject(value)) return [[path, value]]
  return Object.entries(value).flatMap(([k, v]) => (path.length === 0 && k === 'version' ? [] : leaves(v, [...path, k])))
}

/** Where the line of an unknown field goes: with the area of its document when the table knows one, else Other. */
const areaOfKey = (key: string): Area =>
  Object.entries(FIELDS).find(([id]) => id.startsWith(`${key}.`))?.[1].area ?? 'Other'

export function preferenceLines(items: UserPreferences['items'], libraries: LibraryNames = null): PreferenceLine[] {
  return items.flatMap((item) =>
    leaves(item.value).flatMap(([path, value]): PreferenceLine[] => {
      if (value === undefined) return []
      const id = [item.key, ...path].join('.')
      const field = FIELDS[id]
      if (field) return [{ area: field.area, label: field.label, value: field.show(value, libraries) }]
      return [{ area: areaOfKey(item.key), label: id, value: JSON.stringify(value) }]
    }),
  )
}

/** The areas that hold something, in the order of `AREAS`, each with when it last changed. */
export function preferenceSections(prefs: UserPreferences, libraries: LibraryNames = null): PreferenceSection[] {
  const lines = preferenceLines(prefs.items, libraries)
  const changed = new Map<Area, string>()
  for (const item of prefs.items) {
    const areas = new Set(leaves(item.value).map(([path]) => FIELDS[[item.key, ...path].join('.')]?.area ?? areaOfKey(item.key)))
    for (const area of areas) {
      const seen = changed.get(area)
      if (!seen || Date.parse(item.updated_at) > Date.parse(seen)) changed.set(area, item.updated_at)
    }
  }
  const titles = prefs.title_count
  const note = titles > 0 ? `${titles.toLocaleString()} ${titles === 1 ? 'title has' : 'titles have'} their own audio or subtitle choice.` : undefined
  return AREAS.flatMap((area): PreferenceSection[] => {
    const own = lines.filter((l) => l.area === area)
    const sectionNote = area === 'Subtitles and languages' ? note : undefined
    if (own.length === 0 && !sectionNote) return []
    return [{ area, lines: own, changedAt: changed.get(area) ?? null, ...(sectionNote ? { note: sectionNote } : {}) }]
  })
}
