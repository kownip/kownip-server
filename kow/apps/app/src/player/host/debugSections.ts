import type { components } from '@kow/shared'
import { audioCodecName, audioFormat, videoCodecName } from '../../title/specs'
import type { StreamMode } from '../controller/PlayerController'
import type { HlsStats } from '../engine'
import { formatBytes } from '../../bytes'

type VideoFile = components['schemas']['VideoFile']

/** What the player measures while it plays. */
export interface PlayerStats {
  hls?: HlsStats
  playerWidth: number
  playerHeight: number
  videoWidth: number
  videoHeight: number
  /** Seconds loaded after the current position. */
  bufferAhead: number
  frames?: { dropped: number; total: number }
}

export interface DebugSource {
  stats: PlayerStats
  file?: VideoFile
  stream?: StreamMode
  /** The number of the audio track that plays. */
  audioNumber: number
  /** How moss processes each track, and why ("Transcoding video · HEVC isn't supported"). */
  videoNote?: string
  audioNote?: string
}

export interface DebugSection { title: string; rows: [label: string, value: string][] }

const HDR: Record<string, string> = { hdr10: 'HDR10', hlg: 'HLG', dolby_vision: 'Dolby Vision' }
const PACKAGERS: Record<string, string> = { fmp4: 'fMP4', mpegts: 'MPEG-TS', webm: 'WebM' }

/** A codec in a playlist (RFC 6381, "avc1.640028") to the name the probe gives it ("h264"). */
const PLAYLIST_CODECS: [RegExp, string][] = [
  [/^avc[13]/i, 'h264'], [/^(hvc1|hev1|dvh1|dvhe)/i, 'hevc'], [/^av01/i, 'av1'], [/^vp0?9/i, 'vp9'],
  [/^(ac-3|mp4a\.a5)/i, 'ac3'], [/^(ec-3|mp4a\.a6)/i, 'eac3'], [/^mp4a\.(69|6b|40\.34)/i, 'mp3'], [/^mp4a/i, 'aac'],
]
const fromPlaylist = (codec: string | undefined) => codec && (PLAYLIST_CODECS.find(([match]) => match.test(codec))?.[1] ?? codec)

const bitrate = (bps: number) => (bps >= 1e6 ? `${(bps / 1e6).toFixed(1)} Mbps` : `${Math.round(bps / 1e3)} kbps`)
const size = (w: number | undefined, h: number | undefined) => (w && h ? `${w} × ${h}` : undefined)
const line = (...parts: (string | false | undefined)[]) => parts.filter(Boolean).join(' · ') || undefined

/** The debug info panel's content. A value that is not known has no row, and a section without rows is left out. */
export function debugSections({ stats, file, stream, audioNumber, videoNote, audioNote }: DebugSource): DebugSection[] {
  const { hls, frames } = stats
  const video = file?.tracks.find((t) => t.type === 'video')
  const audio = file?.tracks.find((t) => t.type === 'audio' && t.number === audioNumber)
  // A track that is sent as it is keeps the file's codec, also when the playlist does not name one.
  const sent = (track: 'video' | 'audio', codec: string | undefined) => {
    const asIs = (stream?.processing?.[track] ?? stream?.mode) === 'remux'
    return fromPlaylist(track === 'video' ? hls?.videoCodec : hls?.audioCodec) ?? (asIs ? codec : undefined)
  }
  const videoSent = sent('video', video?.codec)
  const audioSent = sent('audio', audio?.codec)
  const sections: { title: string; rows: [string, string | undefined][] }[] = [
    { title: 'Player', rows: [
      ['Engine', hls ? `HLS.js ${hls.version}` : 'Browser'],
      ['Player size', size(stats.playerWidth, stats.playerHeight)],
      ['Dropped frames', frames && `${frames.dropped} of ${frames.total}`],
      ['Buffer', `${stats.bufferAhead.toFixed(1)} s`],
      ['Download speed', hls?.bandwidth ? bitrate(hls.bandwidth) : undefined],
    ] },
    { title: 'Stream', rows: stream ? [
      ['Format', line(stream.protocol?.toUpperCase(), stream.packager && (PACKAGERS[stream.packager] ?? stream.packager))],
      ['Resolution', size(stats.videoWidth, stats.videoHeight)],
      ['Video', line(videoSent && videoCodecName(videoSent), videoNote)],
      ['Audio', audioNumber ? line(audioSent && audioCodecName(audioSent), audioNote) : undefined],
    ] : [] },
    { title: 'Source file', rows: [
      ['Container', file?.container],
      ['Size', file?.size ? formatBytes(file.size) : undefined],
      ['Average bitrate', file?.size && file.duration_ms ? bitrate((file.size * 8000) / file.duration_ms) : undefined],
      ['Resolution', size(video?.width, video?.height)],
      ['Video', line(video?.codec && videoCodecName(video.codec), video?.hdr_format && (HDR[video.hdr_format] ?? video.hdr_format))],
      ['Audio', audio && line(audioFormat(audio), audio.language !== 'und' && audio.language)],
    ] },
  ]
  return sections
    .map(({ title, rows }) => ({ title, rows: rows.filter((row): row is [string, string] => !!row[1]) }))
    .filter((section) => section.rows.length > 0)
}
