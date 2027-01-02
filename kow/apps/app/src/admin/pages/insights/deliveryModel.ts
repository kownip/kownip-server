/* The words for how a session was delivered and how it ended: the three play methods, the reasons a session closed, the
   refusal codes, and what a transcode did. moss sends these as codes; every code the spec lists has words (deliveryModel.test.ts). */
import type { InsightsCount, InsightsDevices, InsightsHistoryItem, InsightsProblems } from '../../api/queries/insights'
import type { StreamSession } from '../../api/queries/liveActivity'
import { count, shareOf } from './insightsModel'

export type PlayMethod = InsightsHistoryItem['play_method']

/** The play methods, in the order the pages list them. */
export const PLAY_METHODS: PlayMethod[] = ['direct_play', 'direct_stream', 'transcode']

export const PLAY_METHOD_LABEL: Record<PlayMethod, string> = {
  direct_play: 'Direct Play',
  direct_stream: 'Direct Stream',
  transcode: 'Transcode',
}

/** What each method does to the file, for the cards that split by method. */
export const PLAY_METHOD_ABOUT =
  'Direct play sends the file as it is. Direct stream puts the video in a new container or converts the audio, and copies the video. Transcode re-encodes the video, which costs processor time.'

export const methodText = (method: PlayMethod) => PLAY_METHOD_LABEL[method]

export const isPlayMethod = (v: string | null): v is PlayMethod => PLAY_METHODS.includes(v as PlayMethod)

/** The three counts of a split, as "3 direct play · 1 direct stream · 2 transcode"; a method with none is left out. */
export function methodSplit(s: { direct_play: number; direct_stream: number; transcode: number }): string {
  const parts = [
    s.direct_play > 0 ? `${count(s.direct_play)} direct play` : '',
    s.direct_stream > 0 ? `${count(s.direct_stream)} direct stream` : '',
    s.transcode > 0 ? `${count(s.transcode)} transcode` : '',
  ].filter(Boolean)
  return parts.length > 0 ? parts.join(' · ') : 'No session'
}

export type EndReason = Exclude<InsightsHistoryItem['end_reason'], ''>

const END_REASON_TEXT: Record<EndReason, string> = {
  stopped: 'The player stopped',
  idle: 'No request for 5 minutes',
  expired: 'The signed link expired',
  replaced: 'The title was opened again on the same client',
  crashed: 'The server stopped before it closed',
}

/** Why a session closed, in words. An empty reason is a session that is still open. */
export function endReasonText(reason: string): string {
  if (reason === '') return 'Still open'
  return END_REASON_TEXT[reason as EndReason] ?? reason
}

export type TranscodeReason = NonNullable<StreamSession['transcode_reason']>

const TRANSCODE_REASON_TEXT: Record<TranscodeReason, string> = {
  codec_unsupported: 'Codec not supported',
  resolution: 'Resolution above what the player asked for',
  quality: 'Lower bitrate asked for',
  burn_subtitle: 'Subtitles burned into the picture',
  codec_profile: 'Codec profile not supported',
  codec_level: 'Codec level not supported',
  bit_depth: 'Bit depth not supported',
  hdr: 'HDR not supported',
  bitrate: "Over the player's bitrate limit",
  audio_channels: 'More audio channels than the player takes',
}

/** Why a session was transcoded (or its audio converted), as a short phrase: "Codec not supported" is a codec the
    player does not support. Live and the play history use the same words. A code that is not listed is shown as it is. */
export const transcodeReasonText = (code: string) => TRANSCODE_REASON_TEXT[code as TranscodeReason] ?? code

export type RefusalReason = InsightsProblems['refusals']['recent'][number]['reason']

const REFUSAL_TEXT: Record<RefusalReason, string> = {
  cannot_play: 'The client cannot play the file',
  no_playable_file: 'The title has no playable file',
  file_not_found: 'The chosen file is gone',
  not_probed: 'The file was not read yet',
  probe_failed: 'The file could not be read',
  source_unavailable: 'The download source was not available',
  invalid_stream_layout: "The file's download data could not be read",
  transcode_busy: 'Too many videos were converted at once',
}

/** A refusal code in words; a code that is not listed is shown as it is. */
export const refusalText = (code: string) => REFUSAL_TEXT[code as RefusalReason] ?? code

const ERROR_CODE_TEXT: Record<string, string> = {
  client_error: 'A problem in the app',
  player_failed: 'The player stopped with an error',
  load_timeout: 'The video took too long to load',
  connection_lost: 'The connection was lost during playback',
  prepare_timeout: 'The server took too long to prepare the file',
  network: 'The server could not be reached',
  timeout: 'The server did not answer in time',
  server_error: 'The server had a problem',
  internal: 'The server had a problem',
  conversion_failed: 'The conversion of the video failed',
  conversion_error: 'The server did not convert the video',
  conversion_refused: 'The server refused to convert the video',
  cannot_convert: 'The server cannot convert the video',
  invalid_track: 'The chosen track is not in the file',
}

/** The error code of a player report or an issue, in words. Apps and moss can send any code, so one that is not listed is
    written as a sentence: `library_busy` is "Library busy". What is after a colon is a detail of the code. */
export function errorCodeText(code: string): string {
  const name = code.split(':')[0]!
  const plain = name.replaceAll('_', ' ').trim()
  return ERROR_CODE_TEXT[name] ?? REFUSAL_TEXT[name as RefusalReason] ?? (plain ? plain[0]!.toUpperCase() + plain.slice(1) : code)
}

export const ENCODER_KIND_LABEL: Record<string, string> = { hardware: 'Hardware Encoder', software: 'Software (CPU) Encoder' }
export const SUBTITLE_LABEL: Record<string, string> = {
  none: 'No Subtitles',
  burned: 'Burned Into the Picture',
  stream: 'A Track the Player Reads From the Stream',
  file: 'A Separate Subtitle File',
}
export const AUDIO_LABEL: Record<string, string> = { copy: 'Audio Sent As It Is', convert: 'Audio Converted' }

/** The label of a count, from a map of words; a name that is not listed is shown as it is. */
export const named = (words: Record<string, string>, c: InsightsCount) => words[c.name] ?? c.name

/** One client of the matrix: its row of method counts and the share that did not transcode. */
export type ClientRow = InsightsDevices['clients'][number]
export const directShare = (c: Pick<ClientRow, 'sessions' | 'direct_play' | 'direct_stream'>) => shareOf(c.direct_play + c.direct_stream, c.sessions)
