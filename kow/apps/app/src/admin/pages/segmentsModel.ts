// The words and the arithmetic of the Segments pages: what it shares with the title pages, the sources of
// a kind, the budget field and the addresses. No React here, so the rules have tests of their own.
import { SEGMENTS_PATH } from '../components/navItems'
import { SOURCE_LABEL, segmentPaths } from '../../segments'
import type { SegmentCandidate, SegmentKind, SegmentLibraryScope, SegmentSource } from '../../queries/segments'
import { GB } from '../../bytes'

export {
  KIND_LABEL, KIND_ORDER, RULE_LABEL, SOURCE_LABEL, confidenceText, draftOf, formatTime, includeOf, parseTime, ruleOf, spanText, spansOf, timelineBlocks,
  type DraftSpan, type SeriesRule, type SpansResult,
} from '../../segments'

export const MODE_LABEL: Record<SegmentLibraryScope['mode'], string> = { off: 'Off', new: 'New files', all: 'All files' }

/** A kind's candidates by source, in the order moss lists the sources' labels. */
export function candidatesBySource(candidates: readonly SegmentCandidate[], kind: SegmentKind): [SegmentSource, SegmentCandidate[]][] {
  const by = new Map<SegmentSource, SegmentCandidate[]>()
  for (const c of candidates) if (c.kind === kind) by.set(c.source, [...(by.get(c.source) ?? []), c])
  return (Object.keys(SOURCE_LABEL) as SegmentSource[]).filter((s) => by.has(s)).map((s) => [s, by.get(s)!])
}

/** The budget field's text: GB with up to two decimals, empty for no limit. */
export const budgetText = (bytes: number | null) => (bytes === null ? '' : String(Math.round((bytes / GB) * 100) / 100))

/** The field's text as bytes: null for empty (no limit), undefined when it is not a number above 0. */
export function budgetBytes(text: string): number | null | undefined {
  const t = text.trim().replace(',', '.')
  if (t === '') return null
  if (!/^\d+(\.\d+)?$/.test(t)) return undefined
  const bytes = Math.round(Number(t) * GB)
  return bytes >= 1 ? bytes : undefined
}

/** A series' episode files by season, seasons and episodes in order. */
export function groupBySeason<E extends { season_id: string; episode: number }>(episodes: readonly E[], seasons: readonly { id: string; number: number; title: string }[]) {
  const groups = new Map<string, E[]>()
  for (const e of episodes) groups.set(e.season_id, [...(groups.get(e.season_id) ?? []), e])
  const numberOf = (id: string) => seasons.find((s) => s.id === id)?.number ?? Number.MAX_SAFE_INTEGER
  return [...groups.entries()]
    .sort(([a], [b]) => numberOf(a) - numberOf(b))
    .map(([seasonId, list]) => {
      const season = seasons.find((s) => s.id === seasonId)
      return { seasonId, title: season ? season.title || `Season ${season.number}` : 'Season', episodes: [...list].sort((a, b) => a.episode - b.episode) }
    })
}

/** The addresses in the portal. The title pages open the same ones with the portal's mount point before them. */
export const { series: seriesPath, item: itemPath, file: filePath } = segmentPaths(SEGMENTS_PATH)
