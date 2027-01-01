// The subtitle style: one platform-neutral, versioned document. The same JSON is drawn by the web
// renderer here and, later, by other clients.

export type SubtitleEdge = 'none' | 'outline' | 'outline-shadow' | 'shadow' | 'raised'
export const SUBTITLE_EDGES: readonly SubtitleEdge[] = ['none', 'outline', 'outline-shadow', 'shadow', 'raised']

/** Ids of the curated fonts (see fonts.ts). Kept here so the spec has no import cycle. */
export const SUBTITLE_FONT_IDS = ['sans', 'serif', 'rounded', 'mono', 'dyslexia'] as const
export type SubtitleFontId = (typeof SUBTITLE_FONT_IDS)[number]

export interface SubtitleBackground {
  /** Box colour, `#rrggbb`. */
  color: string
  /** 0 (no box) to 1 (solid). */
  opacity: number
  /** Horizontal padding of the box in em of the text size (the vertical padding is half). */
  padding: number
}

export interface SubtitleStyle {
  version: 1
  /** The named preset this style started from. */
  preset: string
  /** Text height as a percent of the video height. */
  size: number
  font: SubtitleFontId
  /** Text colour, `#rrggbb`. */
  color: string
  background: SubtitleBackground
  edge: SubtitleEdge
  /** Edge colour, `#rrggbb`: the outline and the shadow. */
  edgeColor: string
  /** How heavy the edge is: a multiplier on the outline width and the shadow's distance and blur (1 is as designed). */
  edgeSize: number
  /** Which way a shadow or raised edge falls, in degrees clockwise from the right: 0 right, 90 down, 180 left, 270 up. */
  edgeAngle: number
  /** Distance of the text from the bottom (or top) of the safe area, as a percent of the safe area. */
  position: number
  /** Whether ASS and SSA tracks use this style instead of their own. */
  overrideEmbedded: boolean
}

/** The fields a person can change on top of a preset. */
export type SubtitleOverrides = Partial<Omit<SubtitleStyle, 'version' | 'preset' | 'background'>> & {
  background?: Partial<SubtitleBackground>
}

export const SUBTITLE_LIMITS = {
  size: { min: 2, max: 12 },
  position: { min: 0, max: 80 },
  opacity: { min: 0, max: 1 },
  padding: { min: 0, max: 1 },
  edgeSize: { min: 0.5, max: 3 },
  edgeAngle: { min: 0, max: 360 },
} as const

export const DEFAULT_SUBTITLE_STYLE: SubtitleStyle = {
  version: 1,
  preset: 'default',
  size: 5,
  font: 'sans',
  color: '#ffffff',
  background: { color: '#000000', opacity: 0, padding: 0.3 },
  edge: 'outline',
  edgeColor: '#000000',
  edgeSize: 1,
  edgeAngle: 45,
  position: 6,
  overrideEmbedded: true,
}

const clamp = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n))

function num(v: unknown, min: number, max: number): number | undefined {
  const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? Number(v) : NaN
  return Number.isFinite(n) ? clamp(n, min, max) : undefined
}

/** `#rgb` or `#rrggbb` in, `#rrggbb` out; anything else (including CSS functions) is rejected. */
export function normalizeColor(v: unknown): string | undefined {
  if (typeof v !== 'string') return undefined
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(v.trim())
  if (!m) return undefined
  const h = (m[1] ?? '').toLowerCase()
  return '#' + (h.length === 3 ? [...h].map((c) => c + c).join('') : h)
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** Keep only the valid, clamped fields of an unknown value. Never throws. */
export function normalizeOverrides(raw: unknown): SubtitleOverrides {
  const out: SubtitleOverrides = {}
  if (!isRecord(raw)) return out
  const size = num(raw.size, SUBTITLE_LIMITS.size.min, SUBTITLE_LIMITS.size.max)
  if (size !== undefined) out.size = size
  if (typeof raw.font === 'string' && (SUBTITLE_FONT_IDS as readonly string[]).includes(raw.font)) out.font = raw.font as SubtitleFontId
  const color = normalizeColor(raw.color)
  if (color) out.color = color
  if (typeof raw.edge === 'string' && (SUBTITLE_EDGES as readonly string[]).includes(raw.edge)) out.edge = raw.edge as SubtitleEdge
  const edgeColor = normalizeColor(raw.edgeColor)
  if (edgeColor) out.edgeColor = edgeColor
  const edgeSize = num(raw.edgeSize, SUBTITLE_LIMITS.edgeSize.min, SUBTITLE_LIMITS.edgeSize.max)
  if (edgeSize !== undefined) out.edgeSize = edgeSize
  const edgeAngle = num(raw.edgeAngle, SUBTITLE_LIMITS.edgeAngle.min, SUBTITLE_LIMITS.edgeAngle.max)
  if (edgeAngle !== undefined) out.edgeAngle = edgeAngle
  const position = num(raw.position, SUBTITLE_LIMITS.position.min, SUBTITLE_LIMITS.position.max)
  if (position !== undefined) out.position = position
  if (typeof raw.overrideEmbedded === 'boolean') out.overrideEmbedded = raw.overrideEmbedded
  if (isRecord(raw.background)) {
    const bg: Partial<SubtitleBackground> = {}
    const bc = normalizeColor(raw.background.color)
    if (bc) bg.color = bc
    const opacity = num(raw.background.opacity, SUBTITLE_LIMITS.opacity.min, SUBTITLE_LIMITS.opacity.max)
    if (opacity !== undefined) bg.opacity = opacity
    const padding = num(raw.background.padding, SUBTITLE_LIMITS.padding.min, SUBTITLE_LIMITS.padding.max)
    if (padding !== undefined) bg.padding = padding
    if (Object.keys(bg).length) out.background = bg
  }
  return out
}

/** The preset with each override layer applied in order (later layers win). Layers are sanitised. */
export function resolveStyle(preset: SubtitleStyle, ...layers: Array<SubtitleOverrides | null | undefined>): SubtitleStyle {
  let out: SubtitleStyle = { ...preset, background: { ...preset.background } }
  for (const layer of layers) {
    if (!layer) continue
    const { background, ...rest } = normalizeOverrides(layer)
    out = { ...out, ...rest, background: { ...out.background, ...background } }
  }
  return out
}

/** A complete, valid style from whatever was stored: missing, old or garbage values fall back to the defaults. */
export function normalizeStyle(raw: unknown): SubtitleStyle {
  const preset = isRecord(raw) && typeof raw.preset === 'string' && raw.preset.length > 0 && raw.preset.length <= 64
    ? raw.preset
    : DEFAULT_SUBTITLE_STYLE.preset
  return { ...resolveStyle(DEFAULT_SUBTITLE_STYLE, normalizeOverrides(raw)), version: 1, preset }
}
