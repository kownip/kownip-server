import { getConfig, type components } from '@kow/shared'
import pkg from '../../package.json'
import { deleteProgress, fileDownload, putProgress, startPlayback, type PlaybackRequest, type Progress } from '../queries/playback'
import { loadPreference, savePreference } from '../queries/preferences'
import { randomId } from '../randomId'
import { codecsFor, playbackProbe, playsDolbyVision, videoLimits } from './capabilities'
import { fileOfPick, type AudioPick, type SubtitlePick } from './picks'

export { fileOfPick, type AudioPick, type SubtitlePick }

export type { Progress }

const codecs = codecsFor(playbackProbe())

/** What this browser decodes, sent with the playback request so moss can remux or transcode to fit. */
export const PROFILE = {
  protocols: ['hls'],
  packagers: ['mpegts', 'fmp4'],
  video_codecs: codecs.video,
  audio_codecs: codecs.audio,
  video_limits: videoLimits(playsDolbyVision()),
} satisfies components['schemas']['ClientProfile']

/** A length of time as "1h 5m" or "31m". */
export function clock(ms: number): string {
  const s = Math.floor(ms / 1000)
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  return h > 0 ? `${h}h ${m}m` : `${m}m`
}

/** Whether a saved position is partway through: the one state that shows time left. A watched title is, while it is played again. */
export function isPartial(progress: Progress | null | undefined): progress is Progress {
  return !!progress && (!progress.watched || !!progress.replay) && progress.position_ms > 0 && progress.duration_ms > progress.position_ms
}

/** Where Play starts for a person who wants to go on: the place that the page shows. Without one it is undefined, and the
    player starts at the place that moss has saved (the page did not ask yet, or it is old), or at the beginning. */
export const resumeAt = (progress: Progress | null | undefined): number | undefined => (isPartial(progress) ? progress.position_ms : undefined)

/** The viewer's choices for one play request, each optional: moss picks when it is left out. A track pick names its
    file, and a request names one file only: a pick of another file than `fileId` is not sent. */
export interface PlayChoice {
  /** A specific file of the item, for a version other than moss's pick. */
  fileId?: string
  /** The audio track of a file, or a preferred language. */
  audio?: AudioPick
  /** A preset forces a transcode capped at that height. `auto` (or left out) and `original` play the file as it is when
      this browser can. If not, `auto` lets moss choose a height that it converts in time; `original` keeps the file's. */
  quality?: Quality
  /** With `auto`: the height of a conversion that did not keep up. The new one is lower. */
  below?: number
  /** The viewer's pick for this stream, over what their settings say; left out, the settings decide. */
  subtitle?: SubtitlePick
  /** The Watch Party room that plays the item: a member who has no access to its library plays it with the room's pass. */
  room?: string
}


export type Quality = components['schemas']['PlaybackRequest']['quality']
/** The presets moss accepts, best first, with the name the player shows and the height a preset caps the picture at. */
export const QUALITIES: { id: Quality; label: string; height?: number }[] = [
  { id: 'auto', label: 'Automatic' },
  { id: 'original', label: 'Original' },
  { id: '1080p', label: '1080p', height: 1080 },
  { id: '720p', label: '720p', height: 720 },
  { id: '480p', label: '480p', height: 480 },
]

/** The request's own `preferences`, which win over the viewer's saved settings and the server's defaults. */
export function preferencesOf(choice: PlayChoice): Pick<PlaybackRequest, 'preferences' | 'subtitle_track' | 'burn_subtitle' | 'audio_track' | 'file_id'> {
  const fileId = choice.fileId ?? fileOfPick(choice.subtitle) ?? fileOfPick(choice.audio)
  const ofFile = <P extends AudioPick | SubtitlePick>(pick: P | undefined) => (pick && 'fileId' in pick && pick.fileId !== fileId ? undefined : pick)
  const sub = ofFile(choice.subtitle)
  const audio = ofFile(choice.audio)
  const preferences: components['schemas']['Preferences'] = {
    ...(audio && 'language' in audio ? { audio_languages: [audio.language] } : {}),
    ...(sub && 'off' in sub ? { subtitle_mode: 'off' as const } : {}),
    ...(sub && 'language' in sub ? { subtitle_mode: 'on' as const, subtitle_languages: [sub.language] } : {}),
  }
  return {
    ...(Object.keys(preferences).length ? { preferences } : {}),
    ...(sub && 'track' in sub ? { subtitle_track: sub.track } : {}),
    ...(sub && 'burn' in sub ? { burn_subtitle: sub.burn } : {}),
    ...(audio && 'track' in audio ? { audio_track: audio.track } : {}),
    ...(fileId ? { file_id: fileId } : {}),
  }
}

/** The browser's name from its user agent: the order matters, as Edge and Opera also say Chrome, and Chrome says Safari. */
export function browserName(userAgent = typeof navigator === 'undefined' ? '' : navigator.userAgent): string {
  if (/Edg\//.test(userAgent)) return 'Edge'
  if (/OPR\/|Opera/.test(userAgent)) return 'Opera'
  if (/Firefox\/|FxiOS\//.test(userAgent)) return 'Firefox'
  if (/Chrome\/|Chromium\/|CriOS\//.test(userAgent)) return 'Chrome'
  if (/Safari\//.test(userAgent)) return 'Safari'
  return ''
}

/** Who asks, for the streams list and the playback history ("kownip Web (Chrome)"). moss accepts 64 characters at most. */
export function clientIdentity(userAgent?: string): { client_name: string; client_version: string } {
  const browser = browserName(userAgent)
  return { client_name: (browser ? `kownip Web (${browser})` : 'kownip Web').slice(0, 64), client_version: String(pkg.version).slice(0, 64) }
}

/** Asks moss how to play an item with the viewer's choices. */
export function requestPlayback(itemId: string, choice: PlayChoice = {}) {
  return startPlayback(itemId, {
    profile: PROFILE,
    ...clientIdentity(),
    player_id: player.id,
    ...preferencesOf(choice),
    ...(choice.quality && choice.quality !== 'auto' ? { quality: choice.quality } : {}),
    ...(choice.below ? { below_height: choice.below } : {}),
    ...(choice.room ? { watch_party: choice.room } : {}),
  })
}

/** Saves the original file of a movie or an episode to the device. moss gives a signed link (relative to the server);
    the link answers with `Content-Disposition: attachment`, so a click on an anchor saves the file and the page stays. */
export async function downloadFile(fileId: string): Promise<void> {
  const res = await fileDownload(fileId)
  const link = document.createElement('a')
  link.href = `${getConfig().apiBase}${res.url}`
  link.download = res.file_name
  link.rel = 'noopener'
  document.body.append(link)
  link.click()
  link.remove()
}

/** This page's player. `seq` puts its saves in order: they can reach moss out of order, and moss keeps the one with the
    highest `seq`. A stream request carries the id too, so that moss knows that the new stream replaces the old one. */
const player = { id: randomId(), seq: 0 }
const nextSave = () => ({ id: player.id, seq: ++player.seq })

/** Marks an item watched, or clears that and its progress when it already was. */
export function setWatched(itemId: string, watched: boolean, durationMs: number): Promise<unknown> {
  return watched
    ? putProgress(itemId, { position_ms: durationMs, duration_ms: durationMs, watched: true, player: nextSave() })
    : deleteProgress(itemId)
}

/** Saves where the viewer is in an item, also when the page closes. moss decides whether that counts as watched: it knows
    the file's duration, and `durationMs` is only what the player found. */
export function saveProgress(itemId: string, positionMs: number, durationMs: number): Promise<unknown> {
  return putProgress(itemId, { position_ms: positionMs, duration_ms: durationMs, player: nextSave() }, true)
}

/** Per-item track choices. Subtitle track numbers are tied to the selected file. */
export type SavedPick = { off: true } | { track: number } | { burn: number }
export interface SavedSubtitle { pick: SavedPick; fileId?: string }
type ItemChoices = components['schemas']['ItemSubtitlePreference']
const subtitleKey = (itemId: string) => `item-subtitle-${itemId}`
const subtitleWrites = new Map<string, Promise<unknown>>()
/** Rejects when the read fails, so a failure is not kept as "no saved choice". */
async function readItemChoices(itemId: string): Promise<ItemChoices | undefined> {
  await subtitleWrites.get(itemId)?.catch(() => {})
  const doc = await loadPreference<ItemChoices>(subtitleKey(itemId))
  return doc?.version === 1 ? doc : undefined
}
/** The saved subtitle choice, or `null` when there is none: react-query does not accept `undefined` as data. */
export async function loadSubtitle(itemId: string): Promise<SavedSubtitle | null> {
  const doc = await readItemChoices(itemId)
  const { pick, fileId } = doc ?? {}
  if (!pick || typeof pick !== 'object') return null
  if (pick.off === true) return { pick: { off: true } }
  if (typeof fileId !== 'string') return null
  if (typeof pick.track === 'number' && Number.isInteger(pick.track) && pick.track > 0) return { pick: { track: pick.track }, fileId }
  if (typeof pick.burn === 'number' && Number.isInteger(pick.burn) && pick.burn > 0) return { pick: { burn: pick.burn }, fileId }
  return null
}
/** The saved audio choice: the track picked of one file, and its language for when that file is not the one played. */
export interface SavedAudio { language?: string; track?: { number: number; fileId: string } }
/** The saved audio choice, or `null` when there is none. A document from before track numbers holds only the language. */
export async function loadItemAudio(itemId: string): Promise<SavedAudio | null> {
  const doc = await readItemChoices(itemId)
  const language = typeof doc?.audioLanguage === 'string' && doc.audioLanguage.trim() ? doc.audioLanguage : undefined
  const n = doc?.audioTrack
  const track = typeof n === 'number' && Number.isInteger(n) && n > 0 && typeof doc?.audioFileId === 'string' ? { number: n, fileId: doc.audioFileId } : undefined
  return language || track ? { ...(language ? { language } : {}), ...(track ? { track } : {}) } : null
}
/** The audio pick for `file`: the saved track when it is of this file and the file still has it, else the saved
    language. `undefined` lets the server choose. */
export function audioPickFor(saved: SavedAudio | null | undefined, file: { id: string; tracks: { type: string; number: number }[] } | undefined): AudioPick | undefined {
  const track = saved?.track
  if (track && file && track.fileId === file.id && file.tracks.some((t) => t.type === 'audio' && t.number === track.number)) return { track: track.number, fileId: file.id }
  return saved?.language ? { language: saved.language } : undefined
}
function updateItemChoices(itemId: string, change: Partial<ItemChoices>): Promise<unknown> {
  const previous = subtitleWrites.get(itemId) ?? Promise.resolve()
  const next = previous.catch(() => {}).then(async () => {
    // Read directly: readItemChoices waits for the write queue, which includes this write.
    const doc = await loadPreference<ItemChoices>(subtitleKey(itemId))
    return savePreference(subtitleKey(itemId), { ...doc, ...change, version: 1 })
  })
  subtitleWrites.set(itemId, next)
  void next.finally(() => { if (subtitleWrites.get(itemId) === next) subtitleWrites.delete(itemId) }).catch(() => {})
  return next
}
export function saveSubtitle(itemId: string, pick: SavedPick, fileId?: string): Promise<unknown> {
  return updateItemChoices(itemId, { pick, fileId })
}
export function clearItemSubtitle(itemId: string): Promise<unknown> {
  return updateItemChoices(itemId, { pick: undefined, fileId: undefined })
}
export function clearItemAudio(itemId: string): Promise<unknown> {
  return updateItemChoices(itemId, { audioLanguage: undefined, audioTrack: undefined, audioFileId: undefined })
}
/** Saves the audio track picked of a file, with its language. A track without a language clears the saved language. */
export function saveItemAudio(itemId: string, pick: { track: number; fileId: string; language?: string }): Promise<unknown> {
  return updateItemChoices(itemId, { audioLanguage: pick.language, audioTrack: pick.track, audioFileId: pick.fileId })
}

export { reportPlayback, stopPlayback, type PlaybackReport } from '../queries/playback'
