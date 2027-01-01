import { DEFAULT_SUBTITLE_STYLE, type SubtitleStyle } from './style'

export interface SubtitlePreset {
  id: string
  label: string
  /** One line on what the look is for. */
  note: string
  style: SubtitleStyle
}

/**
 * Ready-made looks. A preset is a full style; a person's changes sit on top as overrides.
 *
 * `fansub` copies the Default style of a Crunchyroll English ASS track (Haibara's Teenage New Game+, S01E11,
 * script 640x360): Trebuchet MS 24, white, black outline 2 plus shadow 1, no box, bottom centre, MarginV 18.
 * Converted: size 24 / 1.161 (Trebuchet ascent + descent, which libass uses to size a font) / 360 = 5.75% of
 * the picture height; outline 2/360 and shadow 1/360 become 0.097em and 0.049em at that size; MarginV 18/360 =
 * 5% of the height, which is position 0. The font is the one difference: Trebuchet MS is not free to ship.
 */
export const SUBTITLE_PRESETS: readonly SubtitlePreset[] = [
  { id: DEFAULT_SUBTITLE_STYLE.preset, label: 'Default', note: 'Clean white text with a thin outline.', style: DEFAULT_SUBTITLE_STYLE },
  {
    id: 'fansub',
    label: 'Fansub',
    note: 'The look of an anime release: white text, black outline and a small drop shadow.',
    style: {
      ...DEFAULT_SUBTITLE_STYLE,
      preset: 'fansub',
      size: 5.75,
      font: 'sans',
      color: '#ffffff',
      background: { color: '#000000', opacity: 0, padding: 0.3 },
      edge: 'outline-shadow',
      position: 0,
    },
  },
  {
    id: 'cinema',
    label: 'Cinema',
    note: 'A warm serif with a soft shadow, like a film print.',
    style: {
      ...DEFAULT_SUBTITLE_STYLE,
      preset: 'cinema',
      size: 5,
      font: 'serif',
      color: '#f6f1e4',
      background: { color: '#000000', opacity: 0, padding: 0.3 },
      edge: 'shadow',
      position: 6,
    },
  },
  {
    id: 'soft-box',
    label: 'Soft Box',
    note: 'Rounded letters on a calm dark panel. Easy to read over any picture.',
    style: {
      ...DEFAULT_SUBTITLE_STYLE,
      preset: 'soft-box',
      size: 5,
      font: 'rounded',
      color: '#ffffff',
      background: { color: '#0b0d14', opacity: 0.62, padding: 0.55 },
      edge: 'none',
      position: 7,
    },
  },
  {
    id: 'high-contrast',
    label: 'High Contrast',
    note: 'Large yellow letters in an easy-to-read face with a heavy outline.',
    style: {
      ...DEFAULT_SUBTITLE_STYLE,
      preset: 'high-contrast',
      size: 6.5,
      font: 'dyslexia',
      color: '#ffe066',
      background: { color: '#000000', opacity: 0, padding: 0.3 },
      edge: 'outline-shadow',
      position: 6,
    },
  },
  {
    id: 'terminal',
    label: 'Terminal',
    note: 'Green monospace on a dark box. Playful, still readable.',
    style: {
      ...DEFAULT_SUBTITLE_STYLE,
      preset: 'terminal',
      size: 4.5,
      font: 'mono',
      color: '#9dff9d',
      background: { color: '#000000', opacity: 0.78, padding: 0.5 },
      edge: 'none',
      position: 8,
    },
  },
]

export const SUBTITLE_PRESET_TABLE: Readonly<Record<string, SubtitleStyle>> =
  Object.fromEntries(SUBTITLE_PRESETS.map((p) => [p.id, p.style]))
