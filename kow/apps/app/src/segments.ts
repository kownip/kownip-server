// The words and times of skip segments (intro, recap, credits) that the title pages and the portal share. No React here.
import type { AdminSegment, SegmentFile, SegmentKind, SegmentSource, SegmentSpan } from './queries/segments'

/** The kinds in the order they come in an episode. */
export const KIND_ORDER: readonly SegmentKind[] = ['recap', 'intro', 'credits', 'post_credits', 'preview']

export const KIND_LABEL: Record<SegmentKind, string> = {
  intro: 'Intro', recap: 'Recap', credits: 'Credits', post_credits: 'After the Credits', preview: 'Preview',
}

export const SOURCE_LABEL: Record<SegmentSource, string> = {
  manual: 'Edited By Hand', chapter: 'Chapter Marks', introdb: 'IntroDB', theintrodb: 'TheIntroDB', aniskip: 'AniSkip',
  plex: 'Plex', fingerprint: 'Audio Match', visual: 'Picture Match', subtitle: 'Subtitle Timing',
}

/** A series' rule as a choice: `library` is no rule (null). */
export type SeriesRule = 'library' | 'include' | 'exclude'
export const RULE_LABEL: Record<SeriesRule, string> = { library: 'As the Library', include: 'Always', exclude: 'Never' }
export const ruleOf = (include: boolean | null | undefined): SeriesRule => (include === true ? 'include' : include === false ? 'exclude' : 'library')
export const includeOf = (rule: SeriesRule): boolean | null => (rule === 'include' ? true : rule === 'exclude' ? false : null)

/** `m:ss`, or `h:mm:ss` from an hour. Whole seconds; the edit form keeps ms when it is not a whole second. */
export function formatTime(ms: number): string {
  const whole = Math.floor(ms / 1000)
  const h = Math.floor(whole / 3600), m = Math.floor((whole % 3600) / 60), s = whole % 60
  const frac = ms % 1000 ? `.${String(ms % 1000).padStart(3, '0').replace(/0+$/, '')}` : ''
  const ss = `${String(s).padStart(2, '0')}${frac}`
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`
}

/** A time to the whole second, for reading. */
export const clockOf = (ms: number) => formatTime(Math.round(ms / 1000) * 1000)

/** A span as words: `1:30 to 2:45`, or `40:12 to the end`. */
export const spanText = (s: { start_ms: number; end_ms: number | null }) =>
  `${formatTime(s.start_ms)} to ${s.end_ms === null ? 'the end' : formatTime(s.end_ms)}`

/** Reads `ss`, `m:ss` or `h:mm:ss`, each with optional decimals on the seconds, as ms. Undefined when it is not a time. */
export function parseTime(text: string): number | undefined {
  const t = text.trim()
  if (!/^\d+(:\d{1,2}){0,2}(\.\d{1,3})?$/.test(t)) return undefined
  const parts = t.split(':')
  const seconds = Number(parts.pop())
  const [h = 0, m = 0] = parts.length === 2 ? parts.map(Number) : [0, ...parts.map(Number)]
  if (parts.length > 0 && seconds >= 60) return undefined
  if (parts.length === 2 && m >= 60) return undefined
  return Math.round(((h * 60 + m) * 60 + seconds) * 1000)
}

export const confidenceText = (c: number) => `${Math.round(c * 100)}%`

/** One row of the edit form: the text in the fields. An empty end is the end of the file. */
export interface DraftSpan { start: string; end: string; final: boolean }

export const draftOf = (segments: readonly AdminSegment[]): DraftSpan[] =>
  segments.map((s) => ({ start: formatTime(s.start_ms), end: s.end_ms === null ? '' : formatTime(s.end_ms), final: s.final }))

export type SpansResult = { ok: true; spans: SegmentSpan[] } | { ok: false; index: number; field: 'start' | 'end' | 'final'; message: string }

/** The rows as spans for moss, in time order, or the first row that is wrong. moss checks the file's length; this checks
    what the form alone can tell. */
export function spansOf(rows: readonly DraftSpan[], kind: SegmentKind, durationMs: number | null): SpansResult {
  const spans: (SegmentSpan & { index: number })[] = []
  for (const [index, row] of rows.entries()) {
    const start = parseTime(row.start)
    if (start === undefined) return { ok: false, index, field: 'start', message: 'Enter the start as m:ss or h:mm:ss.' }
    const end = row.end.trim() === '' ? null : parseTime(row.end)
    if (end === undefined) return { ok: false, index, field: 'end', message: 'Enter the end as m:ss or h:mm:ss, or leave it empty for the end of the file.' }
    if (end !== null && end <= start) return { ok: false, index, field: 'end', message: 'The end must come after the start.' }
    if (durationMs !== null && (start >= durationMs || (end !== null && end > durationMs))) {
      return { ok: false, index, field: end !== null && end > durationMs ? 'end' : 'start', message: `The file is ${formatTime(durationMs)} long.` }
    }
    spans.push({ start_ms: start, end_ms: end, final: kind === 'credits' && row.final, index })
  }
  spans.sort((a, b) => a.start_ms - b.start_ms)
  for (let i = 1; i < spans.length; i++) {
    const before = spans[i - 1]!
    if (before.end_ms == null || before.end_ms > spans[i]!.start_ms) return { ok: false, index: spans[i]!.index, field: 'start', message: 'Two spans overlap.' }
  }
  const finals = spans.filter((s) => s.final)
  if (finals.length > 1) return { ok: false, index: finals[1]!.index, field: 'final', message: 'Only one credits block can be the final one.' }
  return { ok: true, spans: spans.map(({ start_ms, end_ms, final }) => ({ start_ms, end_ms, final })) }
}

/** Where each segment sits on a bar of the file, in percent. Nothing without a length. */
export function timelineBlocks(segments: readonly AdminSegment[], durationMs: number | null): { kind: SegmentKind; left: number; width: number; locked: boolean }[] {
  if (!durationMs) return []
  return segments.map((s) => {
    const end = s.end_ms ?? durationMs
    const left = Math.min(100, (s.start_ms / durationMs) * 100)
    return { kind: s.kind, left, width: Math.max(0.5, Math.min(100 - left, ((end - s.start_ms) / durationMs) * 100)), locked: s.locked }
  })
}

export interface TimeWindow { start_ms: number; len_ms: number }

/** The longest stretch moss reads the sound of. */
const MAX_WINDOW_MS = 1_200_000
const MINUTE = 60_000

/** The part of the file the times editor shows for a kind: where moss looks for it (the first quarter for an intro or a
    recap, the last quarter for the rest, at most ten and five minutes), and every time known for it. */
export function editWindow(file: SegmentFile, kind: SegmentKind): TimeWindow {
  const duration = file.duration_ms ?? 0
  const atStart = kind === 'intro' || kind === 'recap'
  const look = Math.min(duration / 4, atStart ? 10 * MINUTE : 5 * MINUTE)
  const known = [...file.segments, ...file.candidates.filter((c) => !c.stale)].filter((s) => s.kind === kind)
  const pad = 15_000
  const start = Math.max(0, Math.min(atStart ? 0 : duration - look, ...known.map((s) => s.start_ms - pad)))
  const end = Math.min(duration, Math.max(atStart ? look : duration, ...known.map((s) => (s.end_ms ?? duration) + pad)))
  if (end - start <= MAX_WINDOW_MS) return { start_ms: Math.floor(start), len_ms: Math.max(1000, Math.ceil(end - start)) }
  // Times far apart: show the ones in use (the first in the list).
  const middle = known[0] ? (known[0].start_ms + (known[0].end_ms ?? duration)) / 2 : start
  return { start_ms: Math.floor(Math.max(0, Math.min(duration - MAX_WINDOW_MS, middle - MAX_WINDOW_MS / 2))), len_ms: MAX_WINDOW_MS }
}

/** The address of a series, a movie or episode, or a file, under `base` (the Segments tab). A file page names where it
    was opened from. */
export const segmentPaths = (base: string) => ({
  series: (id: string) => `${base}/series/${encodeURIComponent(id)}`,
  item: (id: string, title: string) => `${base}/items/${encodeURIComponent(id)}?${new URLSearchParams({ title })}`,
  file: (id: string, from?: { series?: string; movie?: string; label?: string }) => {
    const q = new URLSearchParams(Object.entries(from ?? {}).filter((e): e is [string, string] => !!e[1]))
    return `${base}/files/${encodeURIComponent(id)}${q.size ? `?${q}` : ''}`
  },
})
