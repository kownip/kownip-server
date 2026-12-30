import { LAYOUT_MEDIA } from './layoutQueries'

/** `(--phone)` in the parameters of an `@media` becomes its query. A name stands alone: a query list cannot be joined with `and`. */
export function layoutMedia(params: string): string {
  if (!params.includes('(--')) return params
  const query = LAYOUT_MEDIA[params.trim().slice(1, -1)]
  if (!query) throw new Error(`@media ${params}: not a layout of layoutQueries.ts, or not alone`)
  return query
}

/** The PostCSS plugin that Vite runs on every style sheet. */
export const layoutMediaPlugin = {
  postcssPlugin: 'kow-layout-media',
  AtRule: { media: (rule: { params: string }) => { const next = layoutMedia(rule.params); if (next !== rule.params) rule.params = next } },
}
