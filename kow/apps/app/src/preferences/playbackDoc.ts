import { queryOptions, useIsMutating, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useToast, type components } from '@kow/shared'
import { loadPreference, savePreference } from '../queries/preferences'

/** The viewer's `playback` preference document on moss. moss reads `subtitles.mode` and `subtitles.language` (and
    `audio.language`) when it picks the tracks of a stream, so this is where "Show subtitles" and "Preferred language" live. */

export type SubtitleMode = 'off' | 'foreign_only' | 'always'
/** An ISO 639 code, or `original` for the title's own language. */
export type SubtitleLanguage = string

export const SEEK_SECONDS_OPTIONS = [5, 10, 15, 30] as const
export type SeekSeconds = (typeof SEEK_SECONDS_OPTIONS)[number]
export const DEFAULT_SEEK_SECONDS: SeekSeconds = 10

export type PlaybackQuality = NonNullable<Doc['quality']>
export const DEFAULT_QUALITY: PlaybackQuality = 'auto'

/** Seconds the player's controls stay up when nothing moves; 0 keeps them up. */
export const HIDE_CONTROLS_OPTIONS = [2, 3, 5, 0] as const
export type HideControlsSeconds = (typeof HIDE_CONTROLS_OPTIONS)[number]
export const DEFAULT_HIDE_CONTROLS: HideControlsSeconds = 3

/** What the player does when the document leaves a setting out. */
export const PLAYBACK_DEFAULTS = {
  autoplay_next_episode: true,
  skip_buttons: true,
  remember_volume: true,
} as const

type Doc = components['schemas']['PlaybackPreference']

const KEY = 'playback'
export const PLAYBACK_PREF_KEY = ['preferences', 'playback'] as const

/** The stored document; none stored (404) is an empty one. */
export async function loadPlaybackDoc(): Promise<Doc> {
  return (await loadPreference<Doc>(KEY)) ?? { version: 1 }
}

export const playbackDocQuery = () =>
  queryOptions({ queryKey: PLAYBACK_PREF_KEY, queryFn: loadPlaybackDoc, staleTime: Infinity })

/** Merge a change into the subtitles part of the document and keep everything else that is in it (audio, autoplay, and
    whatever a newer client wrote). Returns the document as saved. */
export function withSubtitles(doc: Doc, change: { mode?: SubtitleMode; language?: SubtitleLanguage }): Doc {
  return { ...doc, version: 1, subtitles: { ...doc.subtitles, ...change } }
}

export async function saveSubtitles(change: { mode?: SubtitleMode; language?: SubtitleLanguage }): Promise<Doc> {
  const next = withSubtitles(await loadPlaybackDoc(), change)
  await savePreference(KEY, next)
  return next
}

/** Save an audio language without losing the other playback preferences. */
export async function saveAudioLanguage(language: string): Promise<Doc> {
  const doc = await loadPlaybackDoc()
  const next: Doc = { ...doc, version: 1, audio: { ...doc.audio, language } }
  await savePreference(KEY, next)
  return next
}

/** The settings at the top of the document that only clients read. */
export type PlaybackSettings = Partial<Pick<Doc, 'seek_seconds' | 'quality' | 'hide_controls_seconds' | 'skip_buttons' | 'remember_volume' | 'autoplay_next_episode'>>

/** Save top-level settings without losing the other playback preferences. */
export async function savePlaybackSettings(change: PlaybackSettings): Promise<Doc> {
  const doc = await loadPlaybackDoc()
  const next: Doc = { ...doc, ...change, version: 1 }
  await savePreference(KEY, next)
  return next
}

export type PlaybackDocChange =
  | { audio: string }
  | { subtitles: { mode?: SubtitleMode; language?: string } }
  | { settings: PlaybackSettings }

/** Shared query and mutation hook for the viewer's `playback` preference document. */
export function usePlaybackDoc() {
  const client = useQueryClient()
  const toast = useToast()
  const saving = useIsMutating({ mutationKey: PLAYBACK_PREF_KEY }) > 0
  const doc = useQuery(playbackDocQuery())
  const save = useMutation({
    mutationKey: PLAYBACK_PREF_KEY,
    mutationFn: (change: PlaybackDocChange) => {
      if ('audio' in change) return saveAudioLanguage(change.audio)
      if ('subtitles' in change) return saveSubtitles(change.subtitles)
      return savePlaybackSettings(change.settings)
    },
    onSuccess: (next) => client.setQueryData(PLAYBACK_PREF_KEY, next),
    onError: () => toast("Couldn't save playback preferences"),
  })
  return { doc: doc.data, loading: doc.isPending || doc.isError, saving, save: save.mutate }
}
