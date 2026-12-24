/** The kinds Safari gives the stream's subtitle renditions: `forced` is a rendition marked FORCED=YES. */
const STREAM_KINDS = new Set(['subtitles', 'captions', 'forced'])

/** True for a text track that stands for one of the stream's subtitle renditions. */
export function isStreamSubtitle(track: { kind: string }): boolean {
  return STREAM_KINDS.has(track.kind)
}

/** The language part of a tag, so "eng", "en" and "en-US" compare equal. Empty when unknown. */
export function languageOf(tag: string | undefined): string {
  const raw = tag?.trim().toLowerCase() ?? ''
  if (!raw || raw === 'und') return ''
  try {
    return new Intl.Locale(Intl.getCanonicalLocales(raw)[0]!).language
  } catch {
    return raw
  }
}

/** An unknown language on either side does not count against a match. */
function agree(a: string, b: string): boolean {
  return !a || !b || a === b
}

/** Finds the stream text track that carries the file's subtitle track number `active`, and returns its index in
    `tracks` (-1 when none does). The stream lists the file's text tracks in track order, the same tracks as `text`,
    but the player can add tracks of its own and the server can leave out a track it cannot serve. When the counts agree
    and every language lines up, the position decides. Otherwise the track is the same occurrence within its language,
    so the second Spanish track is the second Spanish rendition. */
export function streamTrackIndex(
  tracks: readonly { kind: string; language: string }[],
  text: readonly { number: number; language?: string }[],
  active: number,
): number {
  const choices = [...text].sort((a, b) => a.number - b.number)
  const at = choices.findIndex((c) => c.number === active)
  if (at < 0) return -1
  const candidates = tracks.flatMap((t, i) => (isStreamSubtitle(t) ? [i] : []))
  const want = choices.map((c) => languageOf(c.language))
  const have = candidates.map((i) => languageOf(tracks[i]!.language))
  if (have.length === want.length && want.every((w, i) => agree(w, have[i]!))) return candidates[at]!
  const lang = want[at]!
  const nth = want.slice(0, at).filter((w) => w === lang).length
  const same = candidates.filter((_, i) => have[i] === lang)
  return same[nth] ?? -1
}
