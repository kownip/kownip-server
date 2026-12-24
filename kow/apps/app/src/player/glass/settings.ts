import { defineKey, readStored, writeStored } from '@kow/shared'
import { APP_KEYS } from '../../storageKeys'

/** The look of the glass, each from 0 to 100. The names are the ones the settings page uses. */
export interface GlassLook {
  /** How much of the picture comes through. */
  transparency: number
  blur: number
  /** How far the edges bend the picture. */
  bending: number
  /** The light on the edge. */
  light: number
  shadow: number
}
export interface GlassSettings extends GlassLook { on: boolean }

/** The default: the look the owner chose on 2026-12-23. liquid-glass-js itself is a transparency of 80 (its tint of 0.2) and 50 for
    all the others; this is clearer and less soft, so that the shapes of the film show inside a button. */
export const BALANCED: GlassLook = { transparency: 88, blur: 36, bending: 50, light: 50, shadow: 50 }

export const PRESETS: { name: string; look: GlassLook }[] = [
  { name: 'Clear', look: { transparency: 100, blur: 20, bending: 50, light: 60, shadow: 40 } },
  { name: 'Balanced', look: BALANCED },
  { name: 'Frosted', look: { transparency: 65, blur: 90, bending: 35, light: 40, shadow: 50 } },
]

const FIELDS = Object.keys(BALANCED) as (keyof GlassLook)[]
export const sameLook = (a: GlassLook, b: GlassLook): boolean => FIELDS.every((field) => a[field] === b[field])
/** The preset that `look` is, if it is one. */
export const presetOf = (look: GlassLook): string | undefined => PRESETS.find((preset) => sameLook(preset.look, look))?.name

const share = (raw: unknown, fallback: number) => (typeof raw === 'number' && raw >= 0 && raw <= 100 ? raw : fallback)

/** The glass of the player's controls, on this device. A field that is missing or wrong gets its default. */
export const PLAYER_GLASS = defineKey<GlassSettings>(APP_KEYS.playerGlass, { on: true, ...BALANCED }, (raw) => {
  if (!raw || typeof raw !== 'object') return undefined
  const from = raw as Partial<Record<keyof GlassSettings, unknown>>
  return {
    on: from.on !== false,
    ...Object.fromEntries(FIELDS.map((field) => [field, share(from[field], BALANCED[field])])) as unknown as GlassLook,
  }
})
export const setPlayerGlass = (patch: Partial<GlassSettings>) => writeStored(PLAYER_GLASS, { ...readStored(PLAYER_GLASS), ...patch })

/** What the shaders take: the scale of each setting is set so that the library's look is 80 and 50. Lengths are shares of the picture's size, so the glass looks the same in a large and a small player. */
export interface GlassParams {
  /** 0 to 1: how much of the picture the glass's own colour covers. */
  tint: number
  /** 0 to 1: how much of the full scrim (scrim.ts) goes under the icon. */
  cover: number
  /** The sigma of the blur. */
  sigma: number
  /** A factor on the library's refraction. */
  bend: number
  light: number
  shadow: number
}

/** The library's lengths are pixels of a player of about 1400 x 788, whose size (the root of its area) is this. */
export const REFERENCE = 1050

const mix = (a: number, b: number, t: number) => a + (b - a) * Math.min(1, Math.max(0, t))

export function glassParams(look: GlassLook): GlassParams {
  const { transparency, blur, bending, light, shadow } = look
  // The library steps its blur by sigma and weights the steps with sigma again, so what it draws is the square of half its radius.
  const radius = 4.2 * (blur / 50)
  return {
    tint: 1 - transparency / 100,
    cover: coverOf(transparency),
    sigma: (radius / 2) ** 2 / REFERENCE,
    bend: bending / 50,
    light: light / 50,
    shadow: (shadow / 50) * 0.25,
  }
}

/** The full scrim under dense glass, and less and less of it as the glass gets clearer: there the dark edge that the icon
    itself has (glass.css) keeps it readable. The bend at 80, the library's own transparency, is not tied to the default. */
function coverOf(transparency: number): number {
  return transparency > 80 ? mix(0.6, 0.35, (transparency - 80) / 20) : mix(1, 0.6, transparency / 80)
}

/** Transparency on the plain CSS buttons, for a player without liquid glass: a factor on their scrim, and the opacity of a grey
    under the icon. The default changes nothing. */
export function plainLook({ transparency }: GlassLook): { scrim: number; veil: number } {
  const t = (transparency - BALANCED.transparency) / (100 - BALANCED.transparency)
  return t >= 0 ? { scrim: mix(1, 0.35, t), veil: 0 } : { scrim: 1, veil: mix(0, 0.9, 1 - transparency / BALANCED.transparency) }
}
