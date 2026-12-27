import type { components } from '@kow/shared'
import { PROFILE } from './playback'

type Track = components['schemas']['Track']
type VideoFile = components['schemas']['VideoFile']

const VIDEO: Record<string, string> = { h264: 'H.264', hevc: 'HEVC', h265: 'HEVC', av1: 'AV1', vp9: 'VP9', mpeg2video: 'MPEG-2' }
const AUDIO: Record<string, string> = { ac3: 'AC-3', eac3: 'E-AC-3', aac: 'AAC', dts: 'DTS', truehd: 'TrueHD', flac: 'FLAC', opus: 'Opus', mp3: 'MP3' }
const LAYOUT: Record<number, string> = { 1: '1.0', 2: '2.0', 6: '5.1', 7: '6.1', 8: '7.1' }

/** The height class of a video track: 2160, 1080 or 720, or its own height below those. A wide film is cropped in height
    (1920x800), so its width also counts. */
export function heightClass(t: Track | undefined): number | undefined {
  if (!t?.height) return undefined
  const w = t.width ?? 0
  if (w >= 3400 || t.height >= 2160) return 2160
  if (w >= 1800 || t.height >= 1080) return 1080
  if (w >= 1200 || t.height >= 720) return 720
  return t.height
}

/** "4K", "1080p" or "576p": the resolution of a video track as people know it. */
export function resolution(t: Track | undefined): string | undefined {
  const h = heightClass(t)
  return h === undefined ? undefined : h === 2160 ? '4K' : `${h}p`
}

/** "HEVC": a video codec as people know it. */
export const videoCodecName = (codec: string): string => VIDEO[codec.toLowerCase()] ?? codec.toUpperCase()

/** "E-AC-3": an audio codec as people know it. */
export const audioCodecName = (codec: string): string => AUDIO[codec.toLowerCase()] ?? codec.toUpperCase()

/** "E-AC-3 5.1": the codec and the channels of an audio track. */
export const audioFormat = (t: Track): string =>
  [t.codec && audioCodecName(t.codec), t.channels && (LAYOUT[t.channels] ?? `${t.channels}ch`)].filter(Boolean).join(' ')

/** The playback line of a file: resolution, video codec, then the default audio track, e.g.
    "1080p · H.264 · AC-3 5.1". Only what moss reports, and only what matters for playback. */
export function specLine(file: VideoFile | undefined): string {
  if (!file) return ''
  const video = file.tracks.find((t) => t.type === 'video')
  const tracks = file.tracks.filter((t) => t.type === 'audio')
  const audio = tracks.find((t) => t.default) ?? tracks[0]
  const parts = [
    video && resolution(video),
    video?.codec && videoCodecName(video.codec),
    audio?.codec && audioFormat(audio),
  ]
  return parts.filter(Boolean).join(' · ')
}

/** Whether moss has to transcode this file for this browser: its video, or the default audio track, is a codec the
    browser's profile does not list (HEVC, Opus, E-AC-3 against h264 and aac), or its picture needs a Dolby Vision decoder
    the browser does not have. It mirrors moss's own choice; moss decides. */
export function needsTranscode(file: VideoFile | undefined): boolean {
  if (!file) return false
  const fits = (t: Track | undefined, allowed: string[]) => !t?.codec || allowed.includes(t.codec.toLowerCase())
  const video = file.tracks.find((t) => t.type === 'video')
  const audio = file.tracks.filter((t) => t.type === 'audio')
  const dolbyVision = PROFILE.video_limits.some((l) => l.hdr?.includes('dolby_vision'))
  if (video?.hdr_format === 'dolby_vision' && !video.hdr_base && !dolbyVision) return true
  return !fits(video, PROFILE.video_codecs) || !fits(audio.find((t) => t.default) ?? audio[0], PROFILE.audio_codecs)
}

export interface SubtitleChoice {
  number: number
  /** Short code for the button, "EN". */
  code: string
  /** Language with its notes, "English · forced". */
  name: string
  /** The format as people know it, "PGS", for a tag beside the name. */
  format?: string
  /** Full label for a menu without tags, "English · PGS". */
  label: string
  /** The track's language code, when it has one: the only way to ask moss for a text track. */
  language?: string
  forced: boolean
  /** The track's own title. */
  title?: string
  /** A picture track (PGS, VobSub): it is not text, so it is never in the stream for a native player to show. */
  picture: boolean
  /** The server burns it into the video: a picture track that the player cannot draw itself. */
  burn: boolean
}

const PICTURE = /pgs|vobsub|dvd_sub|dvb_sub|xsub/i
const PGS = /^(hdmv_pgs_subtitle|pgssub|pgs)$/i
/** moss serves a PGS track (in `.sup` segments) only from Matroska, WebM and transport streams; the player draws it with libpgs. */
const drawsPgs = (file: VideoFile | undefined, t: Track) => PGS.test(t.codec ?? '') && /matroska|webm|mpegts/i.test(file?.container ?? '')

const names = typeof Intl !== 'undefined' && 'DisplayNames' in Intl ? new Intl.DisplayNames(['en'], { type: 'language' }) : undefined

/** `und` is the code for "not known"; Intl calls it "root". */
const languageName = ({ language }: Track) => (language && language !== 'und' ? (names?.of(language) ?? language) : 'Unknown')

/** The name of a subtitle codec as people know it. */
const FORMATS: Record<string, string> = {
  subrip: 'SRT', srt: 'SRT', ass: 'ASS', ssa: 'SSA', webvtt: 'VTT', vtt: 'VTT', mov_text: 'TX3G', text: 'Text',
  hdmv_pgs_subtitle: 'PGS', pgssub: 'PGS', dvd_subtitle: 'VobSub', dvb_subtitle: 'DVB', xsub: 'XSUB',
}
const formatOf = (codec?: string) => (codec ? (FORMATS[codec.toLowerCase()] ?? codec.toUpperCase()) : undefined)

/** The file's subtitle tracks as menu choices, labelled by language and format ("English · ASS"). A track's own title is
    mostly the release group's tag, so it stays out unless tracks would read the same: then each gets its title when the titles
    differ ("Signs", "Full"), and a count (1, 2) when they do not. */
export function subtitleChoices(file: VideoFile | undefined): SubtitleChoice[] {
  const tracks = (file?.tracks ?? []).filter((t) => t.type === 'subtitle')
  const plain = tracks.map((t) => {
    const lang = languageName(t)
    return [lang, formatOf(t.codec), t.forced ? 'forced' : undefined].filter(Boolean).join(' · ')
  })
  return tracks.map((t, i) => {
    const same = tracks.filter((_, j) => plain[j] === plain[i])
    const titles = same.map((o) => o.title?.trim())
    const apart = same.length > 1 && titles.every((x) => x) && new Set(titles).size === titles.length
    const suffix = same.length < 2 ? '' : apart ? ` · ${t.title!.trim()}` : ` · ${same.indexOf(t) + 1}`
    const lang = languageName(t)
    const format = formatOf(t.codec)
    return {
      name: [lang, t.forced ? 'forced' : undefined].filter(Boolean).join(' · ') + suffix,
      format,
      number: t.number,
      language: t.language,
      forced: t.forced,
      title: t.title,
      picture: PICTURE.test(t.codec ?? ''),
      burn: PICTURE.test(t.codec ?? '') && !drawsPgs(file, t),
      code: (t.language ?? '?').slice(0, 2).toUpperCase(),
      label: plain[i]! + suffix,
    }
  })
}

export interface AudioChoice {
  /** The track's number, as `Track.number` and the playback response's `tracks.audio` name it. */
  number: number
  /** The track's language code, "en", when it has one. */
  language?: string
  /** Language display name, e.g. "English", with the track's title or count when two tracks read the same. */
  name: string
  /** Codec and channel summary for a badge, e.g. "E-AC-3 5.1". */
  badge?: string
  /** Menu label, "English · E-AC-3 5.1". */
  label: string
  /** The button's value, "English E-AC-3 5.1". */
  short: string
}

/** The file's audio tracks as menu choices, one per track: moss plays a track by its number. Tracks that would read the
    same ("English · AC-3 2.0" twice) get their titles when the titles differ ("Commentary"), and a count (1, 2) when not. */
export function audioChoices(file: VideoFile | undefined): AudioChoice[] {
  const tracks = (file?.tracks ?? []).filter((t) => t.type === 'audio')
  const langOf = languageName
  const plain = tracks.map((t) => [langOf(t), audioFormat(t)].filter(Boolean).join(' · '))
  return tracks.map((t, i) => {
    const same = tracks.filter((_, j) => plain[j] === plain[i])
    const titles = same.map((o) => o.title?.trim())
    const apart = same.length > 1 && titles.every((x) => x) && new Set(titles).size === titles.length
    const suffix = same.length < 2 ? '' : apart ? ` · ${t.title!.trim()}` : ` · ${same.indexOf(t) + 1}`
    const lang = langOf(t)
    const format = audioFormat(t)
    return {
      number: t.number,
      language: t.language || undefined,
      name: lang + suffix,
      badge: format || undefined,
      label: plain[i]! + suffix,
      short: [lang, format].filter(Boolean).join(' ') + suffix.replace(' · ', ' '),
    }
  })
}

/** "4K · HEVC": what a file is, for the video selector. */
export function videoLabel(file: VideoFile | undefined): string {
  if (!file) return '—'
  const video = file.tracks.find((t) => t.type === 'video')
  return [video && resolution(video), video?.codec && videoCodecName(video.codec)].filter(Boolean).join(' · ') || 'File'
}
