import type { SchemeId } from '../scheme'

/** The colours of each scheme that the opening shows: the logo's three stops, and the three fields of the backdrop. The opening is there
    before the style sheet, so it cannot read the tokens. A test checks that they are the ones in `tokens/schemes.css`. */
export const OPENING_COLORS: Record<SchemeId, { logo: readonly string[]; backdrop: readonly string[] }> = {
  moss: { logo: ['#d6f58a', '#9fd35c', '#1e9a96'], backdrop: ['rgba(110, 170, 70, 0.40)', 'rgba(30, 125, 130, 0.36)', 'rgba(70, 120, 45, 0.30)'] },
  ocean: { logo: ['#8fe6dc', '#5fb7e8', '#3a62d6'], backdrop: ['rgba(45, 120, 215, 0.40)', 'rgba(20, 180, 170, 0.38)', 'rgba(70, 80, 205, 0.30)'] },
  canyon: { logo: ['#f8dc8a', '#f0b44c', '#d74632'], backdrop: ['rgba(205, 140, 35, 0.40)', 'rgba(215, 70, 50, 0.38)', 'rgba(170, 110, 25, 0.30)'] },
  nebula: { logo: ['#dccbff', '#b79cf2', '#d24bb0'], backdrop: ['rgba(120, 85, 225, 0.42)', 'rgba(215, 75, 175, 0.34)', 'rgba(65, 80, 215, 0.32)'] },
  blossom: { logo: ['#ffc4a2', '#f08fb0', '#9a3ea0'], backdrop: ['rgba(215, 85, 135, 0.38)', 'rgba(235, 125, 80, 0.34)', 'rgba(145, 60, 155, 0.32)'] },
}
