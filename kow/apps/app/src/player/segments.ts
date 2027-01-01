// Skip segments: which one plays now, what its button says, and where a skip goes. Times are ms on the stream timeline
// (moss's file times); the controller converts the element's time with `timelineOffset.ts` before it asks.
import type { components } from '@kow/shared'

export type PlaybackSegment = components['schemas']['PlaybackSegment']
export type SegmentKind = components['schemas']['SegmentKind']

/** The button text per kind. `post_credits` is a scene of the story, so it has no button. */
export const SKIP_LABELS: Partial<Record<SegmentKind, string>> = {
  intro: 'Skip Intro',
  recap: 'Skip Recap',
  credits: 'Skip Credits',
  preview: 'Skip Preview',
}

/** Where a segment ends: `end_ms`, or the end of the file when it is null. Infinity while the duration is not known. */
export function segmentEnd(segment: PlaybackSegment, durationMs: number): number {
  if (segment.end_ms !== null) return segment.end_ms
  return Number.isFinite(durationMs) && durationMs > 0 ? durationMs : Infinity
}

/** The segment with a skip button that plays at `atMs` (start <= t < end), or null. moss sends them in time order; the
    first one wins where two overlap. */
export function skippableAt(segments: readonly PlaybackSegment[], atMs: number, durationMs: number): PlaybackSegment | null {
  return segments.find((s) => SKIP_LABELS[s.kind] !== undefined && s.start_ms <= atMs && atMs < segmentEnd(s, durationMs)) ?? null
}

/** True for the last credits block: the next episode is offered from its start. A credits block in the middle of an
    episode is not final. */
export const isFinalCredits = (segment: PlaybackSegment | null): boolean => segment?.kind === 'credits' && segment.final
